// SPDX-License-Identifier: GPL-3.0-or-later

//! Values that the tests of several files of this module share.

use std::path::PathBuf;
use std::sync::Arc;

use crate::auth::TokenCache;

use super::{Config, Credentials, Layout, Routes, Source};

pub(super) fn config_for(base_url: &str) -> Config {
    Config {
        layout: Layout {
            root: PathBuf::from("/tmp/root"),
        },
        base_url: base_url.to_string(),
        routes: Routes::default(),
        credentials: None,
        tokens: Arc::new(TokenCache::default()),
        source: Source::Stored,
    }
}

pub(super) fn credentials_for(endpoint: &str) -> Credentials {
    Credentials::new(
        endpoint,
        "the-client-id".to_string(),
        "super-secret-value".to_string(),
    )
    .unwrap()
}
