use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, oneshot};

const TABS: usize = 2;
const PAGE_TIMEOUT: Duration = Duration::from_secs(25);
const SETTLE: Duration = Duration::from_millis(800);
const BLOCKED: [&str; 14] = [
    "*.png", "*.jpg", "*.jpeg", "*.gif", "*.webp", "*.avif", "*.svg", "*.ico", "*.woff",
    "*.woff2", "*.ttf", "*.mp4", "*.webm", "*.mp3",
];

const CHALLENGES: [&str; 3] = [
    "awsWafCookieDomainList",
    "AwsWafIntegration",
    "captcha_container",
];

pub fn challenge(html: &str) -> bool {
    CHALLENGES.iter().any(|marker| html.contains(marker))
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>;

pub struct Browser {
    child: Mutex<Child>,
    commands: Mutex<File>,
    pending: Pending,
    next: AtomicU64,
    tabs: Semaphore,
}

fn pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0; 2];
    assert_eq!(
        unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) },
        0,
        "pipe"
    );
    unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) }
}

impl Browser {
    pub fn launch(program: &str, profile: &str, agent: &str) -> std::io::Result<Browser> {
        let (command_read, command_write) = pipe();
        let (reply_read, reply_write) = pipe();
        let (child_in, child_out) =
            (command_read.into_raw_fd(), reply_write.into_raw_fd());
        let mut command = Command::new(program);
        command
            .args([
                "--headless=new",
                "--remote-debugging-pipe",
                "--no-first-run",
            ])
            .args(["--disable-dev-shm-usage", "--lang=en-US", "--log-level=3"])
            .args(["--disable-blink-features=AutomationControlled"])
            .arg(format!("--user-agent={agent}"))
            .arg(format!("--user-data-dir={profile}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        unsafe {
            command.pre_exec(move || {
                if libc::dup2(child_in, 3) < 0 || libc::dup2(child_out, 4) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn();
        unsafe {
            libc::close(child_in);
            libc::close(child_out);
        }
        let child = child?;
        let pending: Pending = Arc::default();
        let readers = pending.clone();
        std::thread::spawn(move || {
            let mut replies = BufReader::new(File::from(reply_read));
            let mut message = Vec::new();
            while replies
                .read_until(0, &mut message)
                .is_ok_and(|read| read > 0)
            {
                message.pop();
                let parsed: Option<Value> = serde_json::from_slice(&message).ok();
                message.clear();
                let Some(reply) = parsed else { continue };
                let Some(id) = reply["id"].as_u64() else {
                    continue;
                };
                if let Some(sender) = readers.lock().unwrap().remove(&id) {
                    let _ = sender.send(reply);
                }
            }
        });
        Ok(Browser {
            child: Mutex::new(child),
            commands: Mutex::new(File::from(command_write)),
            pending,
            next: AtomicU64::new(1),
            tabs: Semaphore::new(TABS),
        })
    }

    pub fn alive(&self) -> bool {
        self.child
            .lock()
            .unwrap()
            .try_wait()
            .is_ok_and(|status| status.is_none())
    }

    pub async fn call(
        &self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Option<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, sender);
        let mut message = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = message.to_string().into_bytes();
        bytes.push(0);
        if self.commands.lock().unwrap().write_all(&bytes).is_err() {
            self.pending.lock().unwrap().remove(&id);
            return None;
        }
        let reply = tokio::time::timeout(PAGE_TIMEOUT, receiver)
            .await
            .ok()?
            .ok();
        if reply.is_none() {
            self.pending.lock().unwrap().remove(&id);
        }
        reply
            .filter(|reply| reply["error"].is_null())
            .map(|reply| reply["result"].clone())
    }

    pub async fn html(&self, url: &str) -> Option<String> {
        let _tab = self.tabs.acquire().await.ok()?;
        let created = self
            .call(None, "Target.createTarget", json!({"url": "about:blank"}))
            .await?;
        let target = created["targetId"].as_str()?.to_string();
        let html = self.render(&target, url).await;
        self.call(None, "Target.closeTarget", json!({"targetId": target}))
            .await;
        html
    }

    async fn render(&self, target: &str, url: &str) -> Option<String> {
        let attached = self
            .call(
                None,
                "Target.attachToTarget",
                json!({"targetId": target, "flatten": true}),
            )
            .await?;
        let session = attached["sessionId"].as_str()?;
        let session = Some(session);
        self.call(session, "Network.enable", json!({})).await?;
        self.call(session, "Network.setBlockedURLs", json!({"urls": BLOCKED}))
            .await?;
        self.call(session, "Page.navigate", json!({"url": url}))
            .await?;
        let started = Instant::now();
        let evaluate = |expression: &str| {
            self.call(
                session,
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true
                }),
            )
        };
        while started.elapsed() < PAGE_TIMEOUT {
            let state = evaluate("document.readyState").await?;
            if state["result"]["value"] == "complete" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
        tokio::time::sleep(SETTLE).await;
        loop {
            let html = evaluate("document.documentElement.outerHTML").await?;
            let html = html["result"]["value"].as_str()?.to_string();
            if html.contains("main-frame-error") {
                return None;
            }
            if !challenge(&html) {
                return Some(html);
            }
            if started.elapsed() > PAGE_TIMEOUT {
                return None;
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let mut child = self.child.lock().unwrap();
        let _ = child.kill();
        let _ = child.wait();
    }
}
