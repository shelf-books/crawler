// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{Semaphore, oneshot};

const TABS: usize = 2;
const PAGE_TIMEOUT: Duration = Duration::from_secs(25);
const SETTLED_PAGE: &str = "new Promise(done => {
    if (document.readyState != 'complete') return done('');
    setTimeout(() => done(document.documentElement.outerHTML), 800);
})";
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
        while started.elapsed() < PAGE_TIMEOUT {
            tokio::time::sleep(Duration::from_millis(250)).await;
            let read = json!({
                "expression": SETTLED_PAGE,
                "awaitPromise": true,
                "returnByValue": true
            });
            let page = self.call(session, "Runtime.evaluate", read).await;
            let page = page.unwrap_or_default();
            let html = page["result"]["value"].as_str().unwrap_or_default();
            if html.contains("main-frame-error") {
                return None;
            }
            if !html.is_empty() && !challenge(html) {
                return Some(html.into());
            }
        }
        None
    }
}

/// A killed crawler leaves its profiles behind, up to several hundred megabytes.
pub fn remove_abandoned_profiles(directory: &Path) {
    for entry in std::fs::read_dir(directory).into_iter().flatten().flatten() {
        let is_temporary = entry.file_name().to_string_lossy().starts_with(".tmp");
        // Chromium links this to <host>-<process>.
        let lock = std::fs::read_link(entry.path().join("SingletonLock"));
        let lock = lock.unwrap_or_default().to_string_lossy().into_owned();
        let process = lock
            .rsplit('-')
            .next()
            .and_then(|id| id.parse::<u32>().ok());
        let has_ended =
            process.is_some_and(|id| !Path::new(&format!("/proc/{id}")).exists());
        if is_temporary && has_ended {
            let _ = std::fs::remove_dir_all(entry.path());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_only_profiles_of_processes_that_ended() {
        let own = std::process::id();
        let directory = std::env::temp_dir().join(format!("crawler-profiles-{own}"));
        let ended = u32::MAX;
        let profiles = [
            (".tmpended", ended),
            (".tmprunning", own),
            ("crawler-browser", ended),
        ];
        for (name, process) in profiles {
            let profile = directory.join(name);
            std::fs::create_dir_all(&profile).unwrap();
            let lock = format!("host-1-{process}");
            std::os::unix::fs::symlink(lock, profile.join("SingletonLock")).unwrap();
        }
        std::fs::create_dir_all(directory.join(".tmpother")).unwrap();
        remove_abandoned_profiles(&directory);
        let left = std::fs::read_dir(&directory).unwrap().flatten();
        let mut left: Vec<_> = left.map(|entry| entry.file_name()).collect();
        left.sort_unstable();
        assert_eq!(left, [".tmpother", ".tmprunning", "crawler-browser"]);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
