//! The database-backed decisions from client.cpp, world_server.cpp and account_management.cpp.

use crate::crypto::{self, MD5_LEN, MODE_ARGON2, MODE_SCRYPT, SHA1_LEN, SHA512_LEN};
use crate::db::{Account, Admin, Db, World};
use crate::world::NewLsInfo;

#[derive(Clone)]
pub struct Opts {
    pub mode: i32,
    pub auto_create: bool,
    pub unregistered_allowed: bool,
    pub dev_test_bottom: bool,
    pub special_bottom: bool,
    /// `eqemu_loginserver_address` when the environment variable LSPX is set (lspx.rs)
    pub lspx: Option<String>,
}

fn now() -> i64 {
    eq_clock::system_now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn log_err<T>(what: &str, r: Result<T, mysql_async::Error>) -> Option<T> {
    r.map_err(|e| elog!("[db] {what} failed: {e}")).ok()
}

#[derive(Debug, PartialEq)]
pub enum LoginOutcome {
    Success(Account),
    Failed,
}

/// Which legacy modes a stored hash of this length could be (VerifyAndUpdateLoginHash / ValidateWorldServerAdminLogin).
fn legacy_range(len: usize) -> Option<std::ops::RangeInclusive<i32>> {
    match len {
        MD5_LEN => Some(1..=4),
        SHA1_LEN => Some(5..=8),
        SHA512_LEN => Some(9..=12),
        _ => None,
    }
}

/// Client::HandleLogin from the account lookup on, plus AttemptLoginAccountCreation and the DB half of DoSuccessfulLogin.
pub async fn password_login(
    db: &Db,
    o: &Opts,
    user: &str,
    pass: &[u8],
    loginserver: &str,
    client_ip: &str,
) -> LoginOutcome {
    let found = log_err(
        "account lookup",
        db.account_from_context(user, loginserver, "", 0).await,
    )
    .flatten();
    let account = match found {
        Some(a) => {
            // With LSPX the external loginserver is asked where upstream's `security.mode` does not read the stored hash
            // (SCrypt under the default mode): the password may have been changed there since. By the row, not by
            // the name typed: the table finds "EQEMU" too
            let ask_lspx = o.lspx.is_some()
                && a.source_loginserver.eq_ignore_ascii_case("eqemu")
                && ((o.mode != MODE_SCRYPT && a.account_password.starts_with("$7$"))
                    || (o.mode != MODE_ARGON2 && a.account_password.starts_with("$argon2")));
            if ask_lspx || !verify_and_update_login_hash(db, o, user, pass, &a).await {
                // LSPX: a password changed at the external loginserver is learned from it
                match (&o.lspx, loginserver) {
                    (Some(addr), "eqemu") => {
                        log!("[lspx] LSPX | Attempting login account via [{loginserver}]");
                        let id = crate::lspx::check_external(addr, user, pass).await;
                        log!("[lspx] LSPX | External login account id [{id}]");
                        if id == 0 {
                            return LoginOutcome::Failed;
                        }
                        match update_account_password(db, a, pass).await {
                            Some(u) => {
                                log!("[lspx] Updating eqemu account [{id}] password hash");
                                u
                            }
                            None => {
                                elog!("[lspx] Failed to update eqemu account [{id}] password hash");
                                return LoginOutcome::Failed;
                            }
                        }
                    }
                    _ => return LoginOutcome::Failed,
                }
            } else {
                a
            }
        }
        None => {
            // AttemptLoginAccountCreation
            if let (Some(addr), "eqemu") = (&o.lspx, loginserver) {
                log!("[lspx] LSPX | Attempting login account creation via [{loginserver}]");
                let id = crate::lspx::check_external(addr, user, pass).await;
                if id > 0 {
                    log!("[lspx] LSPX | Found and creating eqemu account [{id}]");
                    if let Some(a) =
                        create_account_from_context(db, user, pass, loginserver, "", id).await
                    {
                        a
                    } else {
                        log!("[lspx] LSPX | External authentication failed for user [{user}]");
                        return LoginOutcome::Failed;
                    }
                } else {
                    log!("[lspx] LSPX | External authentication failed for user [{user}]");
                    return LoginOutcome::Failed;
                }
            } else {
                if !(o.auto_create && loginserver == "local") {
                    return LoginOutcome::Failed;
                }
                log!(
                    "[login] CanAutoCreateAccounts enabled, attempting to create account [{user}]"
                );
                match create_account_from_context(db, user, pass, loginserver, "", 0).await {
                    Some(a) => a,
                    // the C++ sends nothing here and the client waits for ever
                    None => return LoginOutcome::Failed,
                }
            }
        }
    };
    let mut a = account;
    a.last_ip_address = client_ip.to_string();
    log_err("last_ip_address update", db.update_account(&a).await);
    LoginOutcome::Success(a)
}

/// Client::VerifyAndUpdateLoginHash
pub async fn verify_and_update_login_hash(
    db: &Db,
    o: &Opts,
    user: &str,
    pass: &[u8],
    a: &Account,
) -> bool {
    let _ = user; // C++ hashes with the stored account_name, not the typed one
    let name = a.account_name.as_bytes();
    if crypto::verify_bg(name, pass, &a.account_password, o.mode).await {
        return true;
    }
    let mode = o.mode.max(MODE_ARGON2);
    let mut insecure = 0;
    if let Some(r) = legacy_range(a.account_password.len()) {
        for i in r {
            if i != mode && crypto::verify_bg(name, pass, &a.account_password, i).await {
                insecure = i;
            }
        }
    }
    if insecure == 0 {
        return false;
    }
    log!(
        "[login] updated insecure password user [{}] from mode [{}] to [{}]",
        a.account_name,
        crypto::mode_name(insecure),
        crypto::mode_name(mode)
    );
    update_account_password(db, a.clone(), pass).await;
    true
}

/// LoginAccountsRepository::UpdateAccountPassword (EncryptPasswordFromContext defaults to SCrypt whatever the config says)
pub async fn update_account_password(db: &Db, mut a: Account, pass: &[u8]) -> Option<Account> {
    a.account_password = crypto::hash_bg(a.account_name.as_bytes(), pass, MODE_SCRYPT).await;
    let n = log_err("password update", db.update_account(&a).await)?;
    (n > 0).then_some(a)
}

/// LoginAccountsRepository::CreateAccountFromContext
pub async fn create_account_from_context(
    db: &Db,
    user: &str,
    pass: &[u8],
    loginserver: &str,
    email: &str,
    login_account_id: u32,
) -> Option<Account> {
    // The C++ creates accounts one at a time, in its loop: two at once would both be MAX(id) + 1.
    static CREATING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let mut a = Account::new_entity();
    a.account_password = crypto::hash_bg(user.as_bytes(), pass, MODE_SCRYPT).await;
    let turn = CREATING.lock().await;
    a.id = if login_account_id > 0 {
        login_account_id
    } else {
        log_err("free id", db.free_account_id(loginserver).await)?
    };
    a.account_name = user.to_string();
    a.account_email = if email.is_empty() {
        "local_creation".into()
    } else {
        email.to_string()
    };
    a.source_loginserver = loginserver.to_string();
    a.last_ip_address = "127.0.0.1".into();
    a.last_login_date = now();
    a.created_at = now();
    let inserted = log_err("account insert", db.insert_account(&a).await).is_some();
    drop(turn);
    let check = log_err(
        "account lookup",
        db.account_from_context(user, loginserver, email, login_account_id)
            .await,
    )
    .flatten();
    if !inserted {
        // Fixed vs C++: the C++ runs synchronously; here a concurrent login for the same new name
        // can have inserted it since this one looked. Only the row in the database counts, and only
        // with this password, so the caller never writes this request's hash over another one's account.
        let c = check?;
        let same = crypto::verify_bg(
            c.account_name.as_bytes(),
            pass,
            &c.account_password,
            MODE_SCRYPT,
        )
        .await;
        return same.then_some(c);
    }
    check.is_some().then(|| {
        log!(
            "[login] created account [{user}] id [{}] loginserver [{loginserver}]",
            a.id
        );
        a
    })
}

/// AccountManagement::CreateLoginServerAccount: id, -1 if it exists, 0 on failure.
pub async fn create_login_server_account(
    db: &Db,
    user: &str,
    pass: &str,
    email: &str,
    ls: &str,
    id: u32,
) -> i64 {
    let exists = log_err(
        "account lookup",
        db.account_from_context(user, ls, email, id).await,
    )
    .flatten();
    if exists.is_some() {
        log!("[api] attempting to create login account for user [{user}] but already exists");
        return -1;
    }
    create_account_from_context(db, user, pass.as_bytes(), ls, email, id)
        .await
        .map_or(0, |a| a.id as i64)
}

/// AccountManagement::CheckLoginserverUserCredentials
pub async fn check_credentials(db: &Db, o: &Opts, user: &str, pass: &str) -> u32 {
    let Some(a) = log_err(
        "account lookup",
        db.account_from_context(user, "local", "", 0).await,
    )
    .flatten() else {
        return 0;
    };
    if crypto::verify_bg(
        user.as_bytes(),
        pass.as_bytes(),
        &a.account_password,
        o.mode,
    )
    .await
    {
        a.id
    } else {
        0
    }
}

/// AccountManagement::UpdateLoginserverUserCredentials
pub async fn update_credentials(db: &Db, user: &str, pass: &str, ls: &str) -> bool {
    let Some(a) = log_err(
        "account lookup",
        db.account_from_context(user, ls, "", 0).await,
    )
    .flatten() else {
        return false;
    };
    update_account_password(db, a, pass.as_bytes()).await;
    log!("[api] account [{user}] source_loginserver [{ls}] credentials updated");
    true
}

/// WorldServer::ValidateWorldServerAdminLogin
pub async fn validate_admin(db: &Db, o: &Opts, user: &str, pass: &str, admin: &Admin) -> bool {
    let (user_b, pass_b) = (user.as_bytes(), pass.as_bytes());
    if crypto::verify_bg(user_b, pass_b, &admin.account_password, o.mode).await {
        return true;
    }
    let mode = o.mode.max(MODE_ARGON2);
    let mut insecure = 0;
    if let Some(r) = legacy_range(admin.account_password.len()) {
        for i in r {
            if i != mode && crypto::verify_bg(user_b, pass_b, &admin.account_password, i).await {
                insecure = i;
            }
        }
    }
    if insecure == 0 {
        return false;
    }
    let mut a = admin.clone();
    a.account_password = crypto::hash_bg(user_b, pass_b, mode).await;
    log_err("admin password update", db.update_admin(&a).await);
    true
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WorldReg {
    pub authorized: bool,
    pub id: u32,
    pub list_type: i32,
    pub trusted: bool,
    pub description: String,
    pub long_name: String,
}

/// The DB part of WorldServer::HandleNewWorldserver (after validation, sanitizing and the duplicate check).
pub async fn register_world(db: &Db, o: &Opts, r: &NewLsInfo, remote_ip: &str) -> WorldReg {
    let mut reg = WorldReg {
        long_name: r.long_name.clone(),
        ..Default::default()
    };
    let mut admin_id = 0;
    if !r.account.is_empty() && !r.password.is_empty() {
        let admin = log_err("admin lookup", db.admin_by_name(&r.account).await).flatten();
        if let Some(admin) = admin
            && admin.id > 0
            && validate_admin(db, o, &r.account, &r.password, &admin).await
        {
            log!(
                "[world] authenticated world admin [{}] ({}) for [{}]",
                r.account,
                admin.id,
                r.short_name
            );
            admin_id = admin.id;
            reg.authorized = true;
        }
    }
    let found = log_err(
        "world lookup",
        db.world_from_context(&r.long_name, &r.short_name, admin_id)
            .await,
    )
    .flatten();
    let mut world = match found {
        None => {
            if !o.unregistered_allowed {
                log!(
                    "[world] [{}] is not registered, and unregistered servers are not allowed",
                    r.long_name
                );
                return reg;
            }
            log!(
                "[world] server [{}] is not registered, handling as unregistered",
                r.long_name
            );
            reg.authorized = true;
            let w = World {
                long_name: r.long_name.clone(),
                short_name: r.short_name.clone(),
                last_ip_address: remote_ip.to_string(),
                login_server_list_type_id: 3,
                last_login_date: now(),
                ..Default::default()
            };
            let id = log_err("world insert", db.insert_world(&w).await).unwrap_or(0);
            if id == 0 {
                log!(
                    "[world] failed to auto-register world server [{}]",
                    r.long_name
                );
                return reg;
            }
            log!(
                "[world] auto-registered world server [{}] with ID [{id}]",
                r.long_name
            );
            // as in C++, this session keeps id 0 and the empty entity below (its UPDATE matches no row)
            World::default()
        }
        Some(w) => {
            reg.description = w.tag_description.clone();
            reg.id = w.id;
            reg.trusted = w.is_server_trusted != 0;
            reg.list_type = w.login_server_list_type_id;
            reg.authorized = true;
            log!(
                "[world] server ID [{}] long_name [{}] short_name [{}] authenticated",
                w.id,
                w.long_name,
                w.short_name
            );
            w
        }
    };
    world.last_login_date = now();
    world.last_ip_address = remote_ip.to_string();
    log_err("world update", db.update_world(&world).await);
    reg.long_name = crate::world::format_world_name(
        &r.long_name,
        reg.list_type,
        o.dev_test_bottom,
        o.special_bottom,
    );
    reg
}

/// WorldServer::ProcessLSAccountUpdate (trusted worlds only; checked by the caller)
pub async fn account_update(db: &Db, user: &str, pass: &str, email: &str) {
    if let Some(mut a) = log_err(
        "account lookup",
        db.account_from_context(user, "local", "", 0).await,
    )
    .flatten()
    {
        a.account_email = email.to_string();
        a.account_password = pass.to_string();
        a.last_ip_address = "0.0.0.0".into();
        log_err("account update", db.update_account(&a).await);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::scratch::with_scratch;
    use mysql_async::prelude::*;

    fn opts() -> Opts {
        Opts {
            mode: 14,
            auto_create: true,
            unregistered_allowed: true,
            dev_test_bottom: false,
            special_bottom: false,
            lspx: None,
        }
    }

    async fn stored(db: &Db, user: &str) -> Account {
        db.account_from_context(user, "local", "", 0)
            .await
            .unwrap()
            .expect("row")
    }

    /// LSPX: an unknown `eqemu` account is created with the external id, and a changed password
    /// is learned from the external loginserver; without LSPX neither happens.
    #[tokio::test]
    async fn lspx_creates_and_updates_eqemu_accounts() {
        with_scratch(|db| async move {
            let ext = crate::lspx::tests::fake_external(101, 777)
                .await
                .to_string();
            let o = Opts {
                lspx: Some(ext),
                ..opts()
            };
            let ip = "1.2.3.4";
            match password_login(&db, &o, "alice", b"pw", "eqemu", ip).await {
                LoginOutcome::Success(a) => assert_eq!(a.id, 777),
                other => panic!("{other:?}"),
            }
            // the same password now checks out locally; a changed one is vouched for by the external
            assert!(matches!(
                password_login(&db, &o, "alice", b"pw", "eqemu", ip).await,
                LoginOutcome::Success(_)
            ));
            assert!(matches!(
                password_login(&db, &o, "alice", b"newpw", "eqemu", ip).await,
                LoginOutcome::Success(_)
            ));
            assert!(matches!(
                password_login(&db, &opts(), "alice", b"newpw", "eqemu", ip).await,
                LoginOutcome::Success(_)
            ));
            assert_eq!(
                password_login(&db, &opts(), "alice", b"other", "eqemu", ip).await,
                LoginOutcome::Failed
            );
            // another loginserver name never asks the external
            assert_eq!(
                password_login(&db, &o, "bob", b"pw", "other", ip).await,
                LoginOutcome::Failed
            );
        })
        .await
    }

    /// LSPX in a mode that does not read the stored hash upstream: the external loginserver decides, and a cached old
    /// password is refused. A name typed as "EQEMU" finds the row but asks nobody, as upstream: refused.
    #[tokio::test]
    async fn lspx_asks_the_external_server_when_the_mode_is_not_the_hashs() {
        with_scratch(|db| async move {
            let ip = "1.2.3.4";
            let yes = crate::lspx::tests::fake_external(101, 777).await;
            let no = crate::lspx::tests::fake_external(102, 0).await;
            for (mode, stored) in [(13, MODE_SCRYPT), (1, MODE_SCRYPT), (14, MODE_ARGON2)] {
                let lspx = |ext: std::net::SocketAddr| Opts {
                    mode,
                    lspx: Some(ext.to_string()),
                    ..opts()
                };
                let first = password_login(&db, &lspx(yes), "alice", b"pw", "eqemu", ip).await;
                let LoginOutcome::Success(mut a) = first else {
                    panic!("{first:?}")
                };
                a.account_password = crypto::hash(b"alice", b"pw", stored);
                db.update_account(&a).await.unwrap();
                for typed in ["eqemu", "EQEMU"] {
                    assert_eq!(
                        password_login(&db, &lspx(no), "alice", b"pw", typed, ip).await,
                        LoginOutcome::Failed,
                        "mode {mode}, {typed}"
                    );
                }
                assert_eq!(
                    password_login(&db, &lspx(yes), "alice", b"pw", "EQEMU", ip).await,
                    LoginOutcome::Failed,
                    "mode {mode}"
                );
                assert!(matches!(
                    password_login(&db, &lspx(yes), "alice", b"pw", "eqemu", ip).await,
                    LoginOutcome::Success(_)
                ));
            }
        })
        .await
    }

    /// Two logins race to auto-create one name: the loser's insert fails. It must not come back
    /// as a success with its own hash (the login then writes that hash over the winner's row).
    #[tokio::test]
    async fn auto_create_race_never_overwrites_the_winner() {
        with_scratch(|db| async move {
            let mut win = Account::new_entity();
            win.id = 60;
            win.account_name = "racer".into();
            win.account_password = crypto::hash("racer", "win", MODE_SCRYPT);
            win.source_loginserver = "local".into();
            win.last_login_date = 1_700_000_000;
            db.insert_account(&win).await.unwrap();
            // the loser picked the same free id (60) before the winner's insert landed
            assert!(
                create_account_from_context(&db, "racer", b"lose", "local", "", 60)
                    .await
                    .is_none()
            );
            let got = create_account_from_context(&db, "racer", b"win", "local", "", 60)
                .await
                .expect("the winner's row, with the winner's password");
            assert_eq!(got.account_password, win.account_password);
            assert_eq!(
                stored(&db, "racer").await.account_password,
                win.account_password
            );
        })
        .await;
    }

    /// The C++ checks one login at a time: logins sent at the same moment are each answered, as if
    /// they had come one after another.
    #[tokio::test(flavor = "multi_thread")]
    async fn logins_at_the_same_moment_are_answered_as_if_one_after_another() {
        with_scratch(|db| async move {
            let at_once = |logins: Vec<(String, &'static str)>| {
                let db = db.clone();
                async move {
                    let tasks: Vec<_> = logins
                        .into_iter()
                        .map(|(user, pass)| {
                            let (db, o) = (db.clone(), opts());
                            tokio::spawn(async move {
                                password_login(&db, &o, &user, pass.as_bytes(), "local", "10.1.2.3")
                                    .await
                            })
                        })
                        .collect();
                    let mut answers = Vec::new();
                    for t in tasks {
                        answers.push(t.await.unwrap());
                    }
                    answers
                }
            };
            let id = |r: &LoginOutcome| match r {
                LoginOutcome::Success(a) => a.id,
                r => panic!("{r:?}"),
            };
            // different new names: each gets an account of its own. The read lock holds back the
            // inserts until every login has had the time to pick its id.
            let mut hold = db.pool.get_conn().await.unwrap();
            hold.query_drop(format!("LOCK TABLES {} READ", db.t.accounts))
                .await
                .unwrap();
            let logins = tokio::spawn(at_once((0..8).map(|i| (format!("new{i}"), "pw")).collect()));
            eq_clock::real::sleep(std::time::Duration::from_secs(5)).await;
            hold.query_drop("UNLOCK TABLES").await.unwrap();
            let new = logins.await.unwrap();
            let mut ids: Vec<u32> = new.iter().map(&id).collect();
            ids.sort();
            assert_eq!(ids, (1..=8).collect::<Vec<u32>>());
            // one new name: the account is one login's, and the other password is refused
            let same = at_once(
                ["a", "b", "a", "b"]
                    .map(|p| ("twin".to_string(), p))
                    .to_vec(),
            )
            .await;
            let won = stored(&db, "twin").await;
            for (r, p) in same.iter().zip(["a", "b", "a", "b"]) {
                if crypto::verify("twin", p, &won.account_password, MODE_SCRYPT) {
                    assert_eq!(id(r), won.id);
                } else {
                    assert_eq!(*r, LoginOutcome::Failed);
                }
            }
        })
        .await;
    }

    /// With no `security.mode` the server runs in mode 13 (Argon2), and new accounts are still
    /// stored as SCrypt: the second login must work.
    #[tokio::test]
    async fn an_auto_created_account_logs_in_again_under_the_default_mode() {
        with_scratch(|db| async move {
            let o = Opts { mode: 13, ..opts() };
            for pass in [&b"pw1"[..], b"pw1"] {
                assert!(matches!(
                    password_login(&db, &o, "newbie", pass, "local", "10.1.2.3").await,
                    LoginOutcome::Success(_)
                ));
            }
            assert_eq!(
                password_login(&db, &o, "newbie", b"bad", "local", "10.1.2.3").await,
                LoginOutcome::Failed
            );
        })
        .await;
    }

    /// A row with id 0 is no account, as in C++. Before, it could be logged in to.
    #[tokio::test]
    async fn a_row_with_id_zero_is_no_account() {
        with_scratch(|db| async move {
            let o = Opts {
                auto_create: false,
                ..opts()
            };
            assert!(create_login_server_account(&db, "zero", "pw", "", "local", 7).await > 0);
            let mut c = db.pool.get_conn().await.unwrap();
            c.query_drop(format!("UPDATE {} SET id = 0", db.t.accounts))
                .await
                .unwrap();
            assert_eq!(
                password_login(&db, &o, "zero", b"pw", "local", "10.1.2.3").await,
                LoginOutcome::Failed
            );
            assert_eq!(check_credentials(&db, &o, "zero", "pw").await, 0);
        })
        .await;
    }

    #[tokio::test]
    async fn login_paths_against_scratch_tables() {
        with_scratch(|db| async move {
            let o = opts();
            // auto create on first login, then the last_ip update
            let LoginOutcome::Success(a) =
                password_login(&db, &o, "newbie", b"pw1", "local", "10.1.2.3").await
            else {
                panic!("auto create")
            };
            assert_eq!(a.id, 1);
            let row = stored(&db, "newbie").await;
            assert_eq!(row.last_ip_address, "10.1.2.3");
            assert_eq!(row.account_email, "local_creation");
            assert!(row.account_password.starts_with("$7$C6..../...."));
            assert!(row.created_at > 0 && row.last_login_date > 0);
            // correct and wrong password
            assert!(matches!(
                password_login(&db, &o, "newbie", b"pw1", "local", "10.9.9.9").await,
                LoginOutcome::Success(_)
            ));
            assert_eq!(stored(&db, "newbie").await.last_ip_address, "10.9.9.9");
            assert_eq!(
                password_login(&db, &o, "newbie", b"bad", "local", "1.1.1.1").await,
                LoginOutcome::Failed
            );
            // auto create off, or a non-local loginserver: unknown accounts fail
            let off = Opts {
                auto_create: false,
                ..o.clone()
            };
            assert_eq!(
                password_login(&db, &off, "ghost", b"x", "local", "1.1.1.1").await,
                LoginOutcome::Failed
            );
            assert_eq!(
                password_login(&db, &o, "ghost", b"x", "eqemu", "1.1.1.1").await,
                LoginOutcome::Failed
            );
            // legacy md5 hash is accepted and upgraded to scrypt
            let mut old = Account::new_entity();
            old.id = 50;
            old.account_name = "oldie".into();
            old.account_password = crypto::hash("oldie", "pw", 3);
            old.source_loginserver = "local".into();
            old.last_login_date = 1_700_000_000;
            db.insert_account(&old).await.unwrap();
            assert!(matches!(
                password_login(&db, &o, "oldie", b"pw", "local", "2.2.2.2").await,
                LoginOutcome::Success(_)
            ));
            // C++ quirk kept: DoSuccessfulLogin then UpdateOne's the account as loaded, writing the old hash back
            let up = stored(&db, "oldie").await;
            assert_eq!(up.account_password, old.account_password);
            assert_eq!(up.last_ip_address, "2.2.2.2");
            // the upgrade write itself (UpdateAccountPassword) stores scrypt
            let upgraded = update_account_password(&db, up.clone(), b"pw")
                .await
                .unwrap();
            assert!(
                stored(&db, "oldie")
                    .await
                    .account_password
                    .starts_with("$7$")
            );
            assert!(crypto::verify(
                "oldie",
                "pw",
                &upgraded.account_password,
                14
            ));
            assert_eq!(
                up.last_login_date, 1_700_000_000,
                "C++ writes the loaded last_login_date back unchanged"
            );
            // next free id follows MAX(id)
            assert_eq!(db.free_account_id("local").await.unwrap(), 51);
            // account management used by the web API
            assert_eq!(
                create_login_server_account(&db, "newbie", "x", "", "local", 0).await,
                -1
            );
            assert_eq!(
                create_login_server_account(&db, "webby", "pw", "w@x", "local", 0).await,
                51
            );
            assert_eq!(check_credentials(&db, &o, "webby", "pw").await, 51);
            assert_eq!(check_credentials(&db, &o, "webby", "no").await, 0);
            assert!(update_credentials(&db, "webby", "pw2", "local").await);
            assert_eq!(check_credentials(&db, &o, "webby", "pw2").await, 51);
            assert!(!update_credentials(&db, "nobody", "pw2", "local").await);
            // LSAccountUpdate writes the raw values
            account_update(&db, "webby", "rawpw", "e@x").await;
            let w = stored(&db, "webby").await;
            assert_eq!(
                (
                    w.account_password.as_str(),
                    w.account_email.as_str(),
                    w.last_ip_address.as_str()
                ),
                ("rawpw", "e@x", "0.0.0.0")
            );
        })
        .await;
    }

    #[tokio::test]
    async fn world_registration_against_scratch_tables() {
        with_scratch(|db| async move {
            let o = opts();
            let info = NewLsInfo { long_name: "My Dev".into(), short_name: "mydev".into(), ..Default::default() };
            // unregistered: inserted, but this session stays id 0 (as C++)
            let r = register_world(&db, &o, &info, "10.0.0.5").await;
            assert!(r.authorized);
            assert_eq!(r.id, 0);
            let w = db.world_from_context("My Dev", "mydev", 0).await.unwrap().unwrap();
            assert_eq!((w.last_ip_address.as_str(), w.login_server_list_type_id), ("10.0.0.5", 3));
            // second time it is registered: id, list type, last ip updated
            let r = register_world(&db, &o, &info, "10.0.0.6").await;
            assert_eq!(r.id, w.id);
            assert_eq!(r.list_type, 3);
            assert_eq!(db.world_from_context("My Dev", "mydev", 0).await.unwrap().unwrap().last_ip_address, "10.0.0.6");
            // dev/test option formats the name for registered standard servers
            let o2 = Opts { dev_test_bottom: true, ..o.clone() };
            assert_eq!(register_world(&db, &o2, &info, "x").await.long_name, "|D| My Dev");
            // unregistered not allowed: rejected, nothing inserted
            let strict = Opts { unregistered_allowed: false, ..o.clone() };
            let other = NewLsInfo { long_name: "Other".into(), short_name: "o".into(), ..Default::default() };
            assert!(!register_world(&db, &strict, &other, "x").await.authorized);
            assert!(db.world_from_context("Other", "o", 0).await.unwrap().is_none());
            // world admin with a legacy sha1 hash: authenticated and upgraded with the configured mode
            let mut c = db.pool.get_conn().await.unwrap();
            c.exec_drop(
                format!("INSERT INTO {} (account_name, account_password, first_name, last_name, email, registration_date, registration_ip_address) VALUES ('wadmin', ?, '', '', '', {sql_now}, '')", db.t.admins, sql_now = eq_clock::sql_now()),
                (crypto::hash("wadmin", "apw", 5),),
            )
            .await
            .unwrap();
            let with_admin = NewLsInfo { account: "wadmin".into(), password: "apw".into(), ..other.clone() };
            assert!(register_world(&db, &strict, &with_admin, "x").await.authorized);
            let admin = db.admin_by_name("wadmin").await.unwrap().unwrap();
            assert!(admin.account_password.starts_with("$7$"));
            assert!(!validate_admin(&db, &o, "wadmin", "wrong", &admin).await);
            // api tokens
            c.query_drop(format!("INSERT INTO {} (token, can_read, can_write) VALUES ('t1', 1, 0)", db.t.tokens)).await.unwrap();
            assert_eq!(db.api_tokens().await.unwrap()[0].token, "t1");
        })
        .await;
    }
}
