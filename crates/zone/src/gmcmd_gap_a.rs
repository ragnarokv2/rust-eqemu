//! GM commands of the gap list, part A (zone/gm_commands/*.cpp) - upstream 1d9cb5c. On the dispatcher of
//! gmcmd.rs and the helpers of gmcmd_cmds.rs; each command keeps the upstream usage text and answers.

use crate::Server;
use crate::gmcmd::Sep;

impl Server {
    /// The commands of this file. False = not one of them.
    pub(crate) async fn run_command_gap_a(&mut self, _id: u16, func: &str, _sep: &Sep) -> bool {
        #[allow(clippy::match_single_binding)]
        match func {
            _ => return false,
        }
    }
}
