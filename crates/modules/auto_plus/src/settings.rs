//! `config/chat/auto-plus.json`: when the app moves a chat up to Auto-plus and back.

use serde::{Deserialize, Serialize};

/// The live settings file (app layer).
pub const FILE: &str = "config/chat/auto-plus.json";

/// The schema version this release reads.
pub const SCHEMA_VERSION: u32 = 1;

/// Auto-plus settings. The defaults are the constants below, never a copy of the file, so the
/// file is no compile input and an edit to it ships without a build.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    /// Counted failures of one step that make a trigger.
    pub step_failures: u32,
    /// Counted failures with one error, the first included, that make a trigger.
    pub error_repeats: u32,
    /// Model calls after an error's first failure within which a repeat of it counts.
    pub repeat_calls: u32,
    /// Model calls after an error's first failure within which a repeat from another step
    /// counts; later, counting that error starts again (replay of 12-23: such late repeats were
    /// not moments to move up).
    pub cross_step_calls: u32,
    /// Model calls on Auto-plus after which the chat goes back to Auto.
    pub max_calls: u32,
    /// Minutes without a model call after which the chat goes back to Auto; also how long a
    /// count and a trigger last after their latest failure.
    pub max_idle_minutes: u32,
    /// Moves up per task; 0 turns Auto-plus off for the whole app.
    pub moves_per_task: u32,
    /// Moves up per chat in any 60 minutes, whatever the task.
    pub moves_per_hour: u32,
    /// Count, and record what would happen, where the agent has no Auto-plus model.
    pub shadow: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            step_failures: 3,
            error_repeats: 2,
            repeat_calls: 20,
            cross_step_calls: 1,
            max_calls: 10,
            max_idle_minutes: 60,
            moves_per_task: 2,
            moves_per_hour: 4,
            shadow: true,
        }
    }
}

impl Settings {
    /// Parse the file strictly: an unknown setting, another schema version or a value out of
    /// range is refused, naming the setting.
    pub fn parse(text: &str) -> Result<Self, String> {
        let settings: Self =
            serde_json::from_str(text).map_err(|error| format!("Invalid {FILE}: {error}"))?;
        settings.validate()?;
        Ok(settings)
    }

    /// Check every value against its range (docs/auto-plus.md, Settings).
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != SCHEMA_VERSION {
            return Err(format!(
                "Invalid {FILE}: schema_version must be {SCHEMA_VERSION}"
            ));
        }
        let ranges = [
            ("step_failures", self.step_failures, 2, 10),
            ("error_repeats", self.error_repeats, 2, 10),
            ("repeat_calls", self.repeat_calls, 2, 200),
            ("cross_step_calls", self.cross_step_calls, 1, 200),
            ("max_calls", self.max_calls, 1, 50),
            ("max_idle_minutes", self.max_idle_minutes, 5, 1440),
            ("moves_per_task", self.moves_per_task, 0, 5),
            ("moves_per_hour", self.moves_per_hour, 1, 20),
        ];
        for (name, value, low, high) in ranges {
            if !(low..=high).contains(&value) {
                return Err(format!("Invalid {FILE}: {name} must be {low} to {high}"));
            }
        }
        Ok(())
    }
}
