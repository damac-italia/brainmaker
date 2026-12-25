// SPDX-License-Identifier: GPL-3.0-or-later

//! The errors of the configuration: settings that do not load, a value that no
//! request can carry, and a content hash that is none.

use std::path::PathBuf;

use thiserror::Error;

use super::{API_BASE_ENV, CredentialError, HASH_LEN, LayoutError, RouteError};
use crate::files::FileError;
use crate::provision::ProvisionError;
use crate::secretstore::StoreError;
use crate::url::BaseUrlError;

/// Settings that do not load. No variant holds a credential.
#[derive(Debug, Error)]
pub enum ConfigError {
    #[error(transparent)]
    Layout(#[from] LayoutError),
    #[error(transparent)]
    Provision(#[from] ProvisionError),
    /// A provisioning file that parses, with a value that no request can
    /// carry.
    #[error("{} is not a usable provisioning file", path.display())]
    Unusable { path: PathBuf, source: ValueError },
    #[error(transparent)]
    Value(#[from] ValueError),
    #[error(transparent)]
    BaseUrl(#[from] BaseUrlError),
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Seal(#[from] StoreError),
    #[error("cannot open {}", path.display())]
    Open { path: PathBuf, source: StoreError },
    /// The source names a position, and no byte of the store.
    #[error("the stored configuration is not valid UTF-8")]
    StoreNotText(#[source] std::str::Utf8Error),
    #[error("the stored configuration is damaged")]
    StoreDamaged(#[source] ProvisionError),
    /// The import wrote a store that holds other settings than the file. The
    /// text names the two paths, and no value.
    #[error(
        "the settings in {} do not match {} after the import, so the file stays",
        store.display(),
        file.display()
    )]
    StoreDiffers { store: PathBuf, file: PathBuf },
    /// The provisioning file is the store, or the temporary file beside it.
    #[error(
        "cannot import {}, because the import writes the sealed settings there. \
         Move the file to another directory and name it with --config <PATH>.",
        path.display()
    )]
    InPlaceOfStore { path: PathBuf },
    #[error(
        "brainmaker is not provisioned. Put the brainmaker.env file that your \
         administrator sent you next to the binary and run it again, or name it \
         with --config <PATH>."
    )]
    NotProvisioned,
    #[error(
        "the configuration has no {API_BASE_ENV}. Ask your administrator for a new \
         brainmaker.env file."
    )]
    NoBaseUrl,
}

/// A credential or a route that no request can carry.
#[derive(Debug, Error)]
pub enum ValueError {
    #[error(transparent)]
    Credential(#[from] CredentialError),
    #[error(transparent)]
    Route(#[from] RouteError),
}

/// A content hash that must not go into a URL or a path.
#[derive(Debug, Error)]
#[error(
    "the server returned the invalid content hash {hash:?}; \
     expected {HASH_LEN} ASCII alphanumeric characters"
)]
pub struct InvalidHash {
    pub(super) hash: String,
}
