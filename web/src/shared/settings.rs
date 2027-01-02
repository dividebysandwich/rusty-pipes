use crate::shared::api;
use crate::shared::api::{Config, Settings};
use crate::shared::connection::{Resource, refresh};
use crate::shared::store::{attempt, store};
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde_json::{Value, json};

/// Changes a setting: shown at once, and what the server has if it refuses.
pub fn change_setting(
    patch: impl FnOnce(&mut Settings),
    field: &'static str,
    value: Value,
    error_key: &'static str,
) {
    store().config.update(|config| {
        if let Some(config) = config {
            patch(&mut config.settings);
        }
    });
    spawn_local(async move {
        if attempt(
            api::set_audio_config(json!({ field: value })),
            error_key,
            None,
        )
        .await
        .is_none()
        {
            refresh(Resource::Config);
        }
    });
}

/// Something of the settings that follows them.
pub fn setting<T: Clone + Send + Sync + 'static>(pick: fn(&Config) -> T, default: T) -> Signal<T> {
    let config = store().config;
    Signal::derive(move || {
        config
            .with(|config| config.as_ref().map(pick))
            .unwrap_or_else(|| default.clone())
    })
}
