//! The opcode files `ClientManager` writes when one is missing (client_manager.cpp `Check*OpcodeFile`).

pub const TITANIUM: &str = "#EQEmu Public Login Server OPCodes\nOP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0021\nOP_ChatMessage=0x0016\nOP_LoginAccepted=0x0017\nOP_ServerListResponse=0x0018\nOP_Poll=0x0029\nOP_EnterChat=0x000f\nOP_PollResponse=0x0011\n";

pub const SOD: &str = "#EQEmu Public Login Server OPCodes\nOP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0022\nOP_ChatMessage=0x0017\nOP_LoginAccepted=0x0018\nOP_ServerListResponse=0x0019\nOP_Poll=0x0029\nOP_LoginExpansionPacketData=0x0031\nOP_EnterChat=0x000f\nOP_PollResponse=0x0011\n";

pub const LARION: &str = "#EQEmu Public Login Server OPCodes\nOP_SessionReady=0x0001\nOP_Login=0x0002\nOP_ServerListRequest=0x0004\nOP_PlayEverquestRequest=0x000d\nOP_PlayEverquestResponse=0x0022\nOP_ChatMessage=0x0017\nOP_LoginAccepted=0x0018\nOP_ServerListResponse=0x0019\nOP_Poll=0x0029\nOP_EnterChat=0x000f\nOP_PollResponse=0x0011\nOP_SystemFingerprint=0x0016\nOP_ExpansionList=0x0030\n";

/// By client version: Titanium, SoD, Larion (the order of the ports)
pub const DEFAULTS: [&str; 3] = [TITANIUM, SOD, LARION];

#[cfg(test)]
mod tests {
    #[test]
    fn every_default_is_an_opcode_file() {
        for text in super::DEFAULTS {
            let ops: Vec<&str> = text.lines().filter(|l| !l.starts_with('#')).collect();
            assert!(ops.len() >= 11 && ops.iter().any(|l| l.starts_with("OP_Login=0x")));
            for l in ops {
                let (name, v) = l.split_once('=').unwrap();
                assert!(name.starts_with("OP_") && u16::from_str_radix(&v[2..], 16).is_ok());
            }
        }
    }
}
