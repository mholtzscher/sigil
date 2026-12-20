//! Find and stop processes owned by the current user.
mod ports;
#[cfg(all(test, target_os = "linux"))]
mod ports_props;
mod scan;
mod view;

use sigil_core::{Command, CommandId, Host, Icon, Manifest, Plugin, View};

/// Desktop process picker.
#[derive(Default)]
pub struct Processes;

impl Processes {
    /// Creates a process picker with no configuration.
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for Processes {
    fn manifest(&self) -> Manifest {
        Manifest::new("processes", "Processes")
            .command(Command::view("kill", "Kill Process").icon(Icon::Symbol("process")))
    }

    fn open(&self, cmd: &CommandId, host: Host) -> Option<Box<dyn View>> {
        if cmd.0 != "kill" {
            return None;
        }
        Some(Box::new(view::Picker::new(&host)))
    }
}

#[cfg(test)]
mod tests;
