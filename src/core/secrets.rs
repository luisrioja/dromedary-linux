//! Passwords and API keys, in the desktop keyring (GNOME Keyring on Omarchy, KWallet, KeePassXC…).
//! Without a keyring service they go to a file only the user can read, and settings says so.

use super::config::{Service, paths, write_atomic};
use libsecret::{COLLECTION_DEFAULT, Schema, SchemaAttributeType, SchemaFlags};
use std::cell::Cell;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

thread_local! {
    static USING_FILE: Cell<bool> = const { Cell::new(false) };
}

/// Whether the last operation had to fall back to the file.
pub fn using_file() -> bool {
    USING_FILE.get()
}

fn schema() -> Schema {
    Schema::new("com.luisrioja.Dromedary", SchemaFlags::NONE, HashMap::from([("service", SchemaAttributeType::String)]))
}

/// The demo and the tests must not read or write the real keyring.
fn keyring_disabled() -> bool {
    std::env::var_os("DROMEDARY_NO_KEYRING").is_some()
}

pub async fn get(service: Service) -> Option<String> {
    if !keyring_disabled() {
        match libsecret::password_lookup_future(Some(&schema()), HashMap::from([("service", service.id())])).await {
            Ok(Some(secret)) => {
                USING_FILE.set(false);
                return Some(secret.into());
            }
            // Nothing there: it may have been saved to the file before a keyring existed.
            Ok(None) => {}
            Err(error) => eprintln!("dromedary: keyring: {}", error.message()),
        }
    }
    let secret = read_file().remove(service.id());
    USING_FILE.set(secret.is_some());
    secret
}

/// `None` deletes it.
pub async fn set(service: Service, secret: Option<&str>) -> Result<(), String> {
    let attributes = HashMap::from([("service", service.id())]);
    if !keyring_disabled() {
        let stored = match secret {
            Some(secret) => {
                let label = format!("Dromedary: {}", service.name());
                libsecret::password_store_future(Some(&schema()), attributes, Some(COLLECTION_DEFAULT), &label, secret).await
            }
            None => libsecret::password_clear_future(Some(&schema()), attributes).await,
        };
        match stored {
            Ok(()) => {
                USING_FILE.set(false);
                return write_file(service, None);
            }
            Err(error) => eprintln!("dromedary: keyring: {}", error.message()),
        }
    }
    USING_FILE.set(secret.is_some());
    write_file(service, secret)
}

fn file() -> PathBuf {
    paths().data.join("secrets.toml")
}

fn read_file() -> BTreeMap<String, String> {
    std::fs::read_to_string(file()).ok().and_then(|text| toml::from_str(&text).ok()).unwrap_or_default()
}

fn write_file(service: Service, secret: Option<&str>) -> Result<(), String> {
    let mut secrets = read_file();
    let changed = match secret {
        Some(secret) => secrets.insert(service.id().into(), secret.into()).as_deref() != Some(secret),
        None => secrets.remove(service.id()).is_some(),
    };
    if !changed {
        return Ok(());
    }
    if secrets.is_empty() {
        return std::fs::remove_file(file()).map_err(|error| error.to_string());
    }
    let text = toml::to_string(&secrets).map_err(|error| error.to_string())?;
    write_atomic(&file(), text.as_bytes(), true).map_err(|error| error.to_string())
}
