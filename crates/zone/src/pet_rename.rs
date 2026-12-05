//! `Client::IsPetNameChangeAllowed`, `GrantPetNameChange`, `ClearPetNameChange`, `ChangePetName`,
//! `InvokeChangePetName` and `Handle_OP_ChangePetName`: the one-time pet rename a quest grants through
//! the data bucket `PetNameChangesAllowed` of the character (or `Pets:AlwaysAllowPetRename`).
use eq_db_repos::tables::character_pet_name::CharacterPetName;
use eq_quest_lua::{BucketScope, DataCall};
use eq_rof2::ops::*;

use crate::{Server, log};

/// `ChangePetName_Struct` {new_pet_name[64], pet_owner_name[64], response_code i32}
const SIZE: usize = 132;
/// `ChangeNameResponse`
const DENIED: i32 = 0;
const ACCEPTED: i32 = 1;
const INELIGIBLE: i32 = -4;
const KEY: &str = "PetNameChangesAllowed";
/// the bucket of `Client::GrantNameChange` (the character's own rename)
const NAME_KEY: &str = "NameChangesAllowed";

impl Server {
    fn pet_name_scope(&self, id: u16) -> BucketScope {
        BucketScope {
            character_id: self.entity.clients.get(&id).map_or(0, |c| c.character_id),
            ..Default::default()
        }
    }

    /// `Client::IsPetNameChangeAllowed`
    pub(crate) async fn is_pet_name_change_allowed(&self, id: u16) -> bool {
        if self.rules.b("Pets:AlwaysAllowPetRename") {
            return true;
        }
        let call = DataCall::BucketGet {
            scope: self.pet_name_scope(id),
            key: KEY.into(),
        };
        crate::data_bucket::run(&self.db, call)
            .await
            .is_some_and(|v| !v.is_empty())
    }

    /// `Client::InvokeChangePetName`: the client opens its rename window
    pub(crate) async fn invoke_change_pet_name(&mut self, id: u16, immediate: bool) {
        if !self.is_pet_name_change_allowed(id).await {
            return;
        }
        let op = if immediate {
            OP_InvokeChangePetNameImmediate
        } else {
            OP_InvokeChangePetName
        };
        if let Some(c) = self.cl(id) {
            c.queue(op, vec![]);
        }
    }

    /// `Client::GrantPetNameChange`
    pub(crate) async fn grant_pet_name_change(&mut self, id: u16) {
        let call = DataCall::BucketSet {
            scope: self.pet_name_scope(id),
            key: KEY.into(),
            value: "true".into(),
            expires: String::new(),
        };
        crate::data_bucket::run(&self.db, call).await;
        self.invoke_change_pet_name(id, true).await;
    }

    /// `Client::IsNameChangeAllowed`: the rule, or the character's `NameChangesAllowed` bucket
    pub(crate) async fn is_name_change_allowed(&self, id: u16) -> bool {
        if self.rules.b("Character:AlwaysAllowNameChange") {
            return true;
        }
        let call = DataCall::BucketGet {
            scope: self.pet_name_scope(id),
            key: NAME_KEY.into(),
        };
        crate::data_bucket::run(&self.db, call)
            .await
            .is_some_and(|v| !v.is_empty())
    }

    /// `Client::GrantNameChange`: the bucket, then the client opens its /changename window
    pub(crate) async fn grant_name_change(&mut self, id: u16) {
        let call = DataCall::BucketSet {
            scope: self.pet_name_scope(id),
            key: NAME_KEY.into(),
            value: "allowed".into(),
            expires: String::new(),
        };
        crate::data_bucket::run(&self.db, call).await;
        self.invoke_change_name_window(id, true).await;
    }

    /// `Client::InvokeChangeNameWindow`: a character allowed a name change has its /changename
    /// window opened now (`immediate`) or reminded (lazy, at zone-in)
    pub(crate) async fn invoke_change_name_window(&mut self, id: u16, immediate: bool) {
        if !self.is_name_change_allowed(id).await {
            return;
        }
        let op = if immediate {
            OP_InvokeNameChangeImmediate
        } else {
            OP_InvokeNameChangeLazy
        };
        if let Some(c) = self.cl(id) {
            c.queue(op, vec![]);
        }
    }

    /// `Client::ClearNameChange`
    pub(crate) async fn clear_name_change(&self, id: u16) {
        let call = DataCall::BucketDelete {
            scope: self.pet_name_scope(id),
            key: NAME_KEY.into(),
        };
        crate::data_bucket::run(&self.db, call).await;
    }

    async fn clear_pet_name_change(&self, id: u16) {
        let call = DataCall::BucketDelete {
            scope: self.pet_name_scope(id),
            key: KEY.into(),
        };
        crate::data_bucket::run(&self.db, call).await;
    }

    /// `Client::ChangePetName`
    async fn change_pet_name(&mut self, id: u16, new_name: &str) -> bool {
        if new_name.is_empty() || !self.is_pet_name_change_allowed(id).await {
            return false;
        }
        let Some(pet) = self.pet_of(id) else {
            return false;
        };
        let same = self
            .entity
            .npcs
            .get(&pet)
            .is_some_and(|n| n.name == new_name.as_bytes());
        if same || !self.surname_ok(new_name).await || self.is_name_used(new_name).await {
            return false;
        }
        let Some(cid) = self.entity.clients.get(&id).map(|c| c.character_id) else {
            return false;
        };
        let row = CharacterPetName {
            character_id: cid as i32,
            name: new_name.to_string(),
        };
        let db = self.db.clone();
        crate::db::ok(
            async {
                let mut conn = db.conn().await?;
                db.repo::<CharacterPetName>()
                    .replace_one(&mut conn, &row)
                    .await
            }
            .await,
            "ChangePetName",
        );
        self.quest_temp_name(pet, Some(new_name.to_string()));
        self.clear_pet_name_change(id).await;
        true
    }

    /// `Client::Handle_OP_ChangePetName`
    pub(crate) async fn handle_change_pet_name(&mut self, id: u16, d: &[u8]) {
        if d.len() != SIZE {
            log!(
                Error,
                "Got OP_ChangePetName of incorrect size. Expected [{SIZE}], got [{}].",
                d.len()
            );
            return;
        }
        let mut out = d.to_vec();
        let name_end = d[..64].iter().position(|&b| b == 0).unwrap_or(64);
        let name = String::from_utf8_lossy(&d[..name_end]).into_owned();
        let code = if !self.is_pet_name_change_allowed(id).await {
            INELIGIBLE
        } else if self.change_pet_name(id, &name).await {
            ACCEPTED
        } else {
            DENIED
        };
        out[128..132].copy_from_slice(&code.to_le_bytes());
        if let Some(c) = self.cl(id) {
            c.queue(OP_ChangePetName, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{Client, ClientState, ConnState};

    fn fixture() -> (Server, u16) {
        crate::timer::set_for_test(0);
        let (mut s, _) = crate::itest::server(0, crate::itest::dead_db(), vec![]);
        let mut c = Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.client_state = ClientState::Connected;
        c.conn_state = ConnState::ClientConnectFinished;
        let id = s.entity.add_client(c);
        (s, id)
    }

    fn request(name: &str) -> Vec<u8> {
        let mut d = vec![0u8; SIZE];
        d[..name.len()].copy_from_slice(name.as_bytes());
        d
    }

    fn answer(s: &Server, id: u16) -> Option<i32> {
        let (_, b) = s.entity.clients[&id]
            .outbox
            .iter()
            .find(|(o, _)| *o == OP_ChangePetName)?;
        Some(i32::from_le_bytes([b[128], b[129], b[130], b[131]]))
    }

    /// Client::InvokeChangeNameWindow: nothing without the right to a name change; with it the
    /// lazy reminder or the immediate window. Before, the zone-in reminder was never sent.
    #[tokio::test]
    async fn the_name_change_window_needs_the_right() {
        let (mut s, id) = fixture();
        s.invoke_change_name_window(id, false).await;
        assert!(s.entity.clients[&id].outbox.is_empty());
        s.rules.set("Character:AlwaysAllowNameChange", "true");
        s.invoke_change_name_window(id, false).await;
        s.invoke_change_name_window(id, true).await;
        let ops: Vec<_> = s.entity.clients[&id]
            .outbox
            .iter()
            .map(|(o, _)| *o)
            .collect();
        assert_eq!(ops, [OP_InvokeNameChangeLazy, OP_InvokeNameChangeImmediate]);
    }

    /// No grant: "not eligible" (-4). The rule opens it, and then the answer is "denied" (0) while
    /// there is no pet to rename. A wrong size is dropped.
    #[tokio::test]
    async fn rename_needs_a_grant_and_a_pet() {
        let (mut s, id) = fixture();
        s.handle_change_pet_name(id, &[0; 10]).await;
        assert_eq!(answer(&s, id), None);
        s.handle_change_pet_name(id, &request("Fluffy")).await;
        assert_eq!(answer(&s, id), Some(INELIGIBLE));
        s.entity.clients.get_mut(&id).unwrap().outbox.clear();
        s.rules.set("Pets:AlwaysAllowPetRename", "true");
        s.handle_change_pet_name(id, &request("Fluffy")).await;
        assert_eq!(answer(&s, id), Some(DENIED));
    }
}
