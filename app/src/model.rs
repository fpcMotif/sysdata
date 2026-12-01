use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Snapshots,
    Simulators,
    Runtimes,
    Xcode,
    Packages,
    Tools,
    Ai,
    Logs,
    Temp,
    Docker,
    Vms,
    Trash,
    Backups,
    Shared,
    Android,
    Apps,
    Projects,
    System,
    Other,
}

impl Category {
    pub const ALL: [Category; 19] = [
        Category::Snapshots,
        Category::Simulators,
        Category::Runtimes,
        Category::Xcode,
        Category::Packages,
        Category::Tools,
        Category::Ai,
        Category::Logs,
        Category::Temp,
        Category::Docker,
        Category::Vms,
        Category::Trash,
        Category::Backups,
        Category::Shared,
        Category::Android,
        Category::Apps,
        Category::Projects,
        Category::System,
        Category::Other,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Category::Snapshots => "Time Machine snapshots",
            Category::Simulators => "Simulator devices",
            Category::Runtimes => "Simulator runtimes",
            Category::Xcode => "Xcode",
            Category::Packages => "Package managers",
            Category::Tools => "Developer tool data",
            Category::Ai => "AI models and tools",
            Category::Logs => "Logs & diagnostics",
            Category::Temp => "Temporary files",
            Category::Docker => "Docker",
            Category::Vms => "Virtual machines",
            Category::Trash => "Trash",
            Category::Backups => "iOS device backups",
            Category::Shared => "Shared & other users",
            Category::Android => "Android",
            Category::Apps => "App data & caches",
            Category::Projects => "Project build folders",
            Category::System => "System",
            Category::Other => "Other large folders",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Safety {
    Safe,
    Review,
    Manual,
}

impl Safety {
    pub fn label(self) -> &'static str {
        match self {
            Safety::Safe => "Safe",
            Safety::Review => "Review",
            Safety::Manual => "Manual",
        }
    }
}
