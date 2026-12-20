use extism_pdk::{FnResult, json, plugin_fn};
use neothesia_plugin_api::{
    PluginAction, PluginCallResponse, PluginEvent, PluginHostInfo, PluginLogLevel,
};

#[plugin_fn]
pub fn neothesia_plugin_init(input: String) -> FnResult<String> {
    let host: PluginHostInfo = json::from_str(&input)?;
    respond(vec![
        PluginAction::Log {
            level: PluginLogLevel::Info,
            message: format!(
                "example plugin initialized on {} {}",
                host.host_name, host.host_version
            ),
        },
        PluginAction::ShowStatus {
            message: "Example plugin loaded".into(),
        },
    ])
}

#[plugin_fn]
pub fn neothesia_plugin_event(input: String) -> FnResult<String> {
    let event: PluginEvent = json::from_str(&input)?;
    let actions = match event {
        PluginEvent::PluginEnabled => Vec::new(),
        PluginEvent::SongLoaded { song } => vec![
            PluginAction::Log {
                level: PluginLogLevel::Info,
                message: format!(
                    "song loaded: {} ({} tracks, {} notes)",
                    song.name, song.track_count, song.note_count
                ),
            },
            PluginAction::ShowStatus {
                message: format!("Example plugin saw song: {}", song.name),
            },
        ],
    };
    respond(actions)
}

#[plugin_fn]
pub fn neothesia_plugin_shutdown(_input: String) -> FnResult<String> {
    respond(vec![PluginAction::Log {
        level: PluginLogLevel::Info,
        message: "example plugin shut down".into(),
    }])
}

fn respond(actions: Vec<PluginAction>) -> FnResult<String> {
    Ok(json::to_string(&PluginCallResponse { actions })?)
}
