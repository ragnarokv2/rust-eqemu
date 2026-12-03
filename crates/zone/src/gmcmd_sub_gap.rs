//! #set / #show / #find sub commands of the gap list (zone/gm_commands/set/*.cpp, show/*.cpp, find/*.cpp) -
//! upstream 1d9cb5c. On `cmd_parent` of gmcmd_cmds.rs; each keeps the upstream usage text and answers.

use crate::Server;
use crate::gmcmd::Sep;

impl Server {
    /// The sub commands of this file (named by the C++ function, e.g. "SetHaste"). False = not one of them.
    pub(crate) async fn run_sub_gap(&mut self, _id: u16, func: &str, _sep: &Sep) -> bool {
        #[allow(clippy::match_single_binding)]
        match func {
            _ => return false,
        }
    }
}
