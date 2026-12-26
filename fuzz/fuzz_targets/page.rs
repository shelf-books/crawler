// Copyright the Shelf contributors
// SPDX-License-Identifier: MIT

#![no_main]

use crawler::sites::{Site, all};
use libfuzzer_sys::fuzz_target;
use std::sync::LazyLock;

static SITES: LazyLock<Vec<Box<dyn Site>>> = LazyLock::new(all);

fuzz_target!(|page: &str| {
    let mut lines = page.splitn(3, '\n');
    let [Some(name), Some(url), Some(body)] = [(); 3].map(|_| lines.next()) else {
        return;
    };
    if let Some(site) = SITES.iter().find(|site| site.name() == name) {
        site.parse(url, body);
    }
});
