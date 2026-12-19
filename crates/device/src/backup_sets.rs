use backup::Backup;
use serde::Serialize;

use crate::tilde;

#[derive(Serialize)]
pub struct BackupSets {
    destination: Option<String>,
    sets: Vec<Set>,
    problem: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Set {
    name: String,
    path: String,
    filters: Vec<String>,
    receive_only: bool,
}

impl BackupSets {
    pub fn read() -> Self {
        match Backup::load() {
            Ok(backup) => Self {
                destination: backup.as_ref().map(|backup| backup.destination.clone()),
                sets: backup
                    .into_iter()
                    .flat_map(|backup| backup.sets)
                    .map(|(name, set)| Set {
                        name,
                        path: tilde::shorten(std::path::Path::new(&set.path)),
                        filters: set.filters,
                        receive_only: set.receive_only,
                    })
                    .collect(),
                problem: None,
            },
            Err(error) => Self {
                destination: None,
                sets: Vec::new(),
                problem: Some(format!("{error:#}")),
            },
        }
    }
}
