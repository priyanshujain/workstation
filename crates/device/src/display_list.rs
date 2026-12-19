use serde::Serialize;

#[derive(Serialize)]
pub struct Displays {
    pinned: Option<String>,
    connected: Vec<Connected>,
    problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Connected {
    name: Option<String>,
    key: String,
    position: String,
    resolution: String,
    frame: [i64; 4],
    builtin: bool,
    main: bool,
    pinned: bool,
}

impl Displays {
    pub fn read() -> Self {
        let pinned = display::config::load();
        let listed = display::platform::list_displays();
        let problem = [pinned.as_ref().err(), listed.as_ref().err()]
            .into_iter()
            .flatten()
            .map(|error| format!("{error:#}"))
            .next();
        let pinned = pinned.ok().and_then(|prefs| prefs.preferred_main);
        let listed = listed.unwrap_or_default();
        let names = if listed.is_empty() {
            Default::default()
        } else {
            display::names::lookup()
        };
        Self {
            pinned: pinned.map(|key| key.to_string()),
            connected: listed
                .iter()
                .map(|info| Connected {
                    name: names.get(&info.id).cloned(),
                    position: display::position_label(&listed, info.id),
                    resolution: format!("{} × {}", info.size.0, info.size.1),
                    key: info.key.to_string(),
                    frame: [
                        info.origin.0.into(),
                        info.origin.1.into(),
                        info.size.0.into(),
                        info.size.1.into(),
                    ],
                    builtin: info.builtin,
                    main: info.main,
                    pinned: pinned == Some(info.key),
                })
                .collect(),
            problem,
        }
    }
}
