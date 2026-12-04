//! `LoginserverCommandHandler` (loginserver_command_handler.cpp, upstream 1d9cb5c): `rust-login [dir] <group:command> [args]`
//! runs one account command against the login database and exits.
//!
//! Differs: the first argument is a command only when it names one (a folder such as `C:\server` also holds a `:`),
//! and `health:check-login` probes the configured SoD port (the C++ has 5999 in the code). Kept C++ behaviour:
//! `web-api-token:create` needs `--read` and `--write` together (the C++ tests `!read || !write` while its message
//! says "or both"); the token text pads a single hex digit on the right (`a0` for 0x0a, `{:0<2x}`).

use crate::db::{Admin, Db};
use crate::{Config, auth, lspx, web};
use rand::RngCore;

struct Command {
    name: &'static str,
    description: &'static str,
    arguments: &'static [&'static str],
    options: &'static [&'static str],
}

const USER_PASS: &[&str] = &["{username}", "{password}"];

/// The C++ function map (a std::map: sorted by name)
const COMMANDS: &[Command] = &[
    Command {
        name: "health:check-login",
        description: "Checks login health using a test user",
        arguments: &[],
        options: &[],
    },
    Command {
        name: "login-user:check-credentials",
        description: "Check user login credentials",
        arguments: USER_PASS,
        options: &[],
    },
    Command {
        name: "login-user:check-external-credentials",
        description: "Check user external login credentials",
        arguments: USER_PASS,
        options: &[],
    },
    Command {
        name: "login-user:create",
        description: "Creates Local Loginserver Account",
        arguments: USER_PASS,
        options: &["--email=*"],
    },
    Command {
        name: "login-user:update-credentials",
        description: "Change user login credentials",
        arguments: USER_PASS,
        options: &[],
    },
    Command {
        name: "web-api-token:create",
        description: "Creates Loginserver API Token",
        arguments: &[],
        options: &["--read", "--write"],
    },
    Command {
        name: "web-api-token:list",
        description: "Lists Loginserver API Tokens",
        arguments: &[],
        options: &[],
    },
    Command {
        name: "world-admin:create",
        description: "Creates Loginserver World Administrator Account",
        arguments: &["{username}", "{password}", "{email}"],
        options: &[],
    },
    Command {
        name: "world-admin:update",
        description: "Update world admin account password",
        arguments: USER_PASS,
        options: &[],
    },
];

/// Whether `a` starts the command handler (a command name or the help flag)
pub fn is_command(a: &str) -> bool {
    a == "-h" || a == "--help" || COMMANDS.iter().any(|c| c.name == a)
}

/// `HandleMenu` with `--help`: the commands by group
fn menu() -> String {
    let width = COMMANDS.iter().map(|c| c.name.len()).max().unwrap_or(0) + 1;
    let mut out = String::from("\n> EQEmulator [Login] CLI Menu\n\n");
    let mut group = "";
    for c in COMMANDS {
        let prefix = c.name.split(':').next().unwrap_or("");
        if prefix != group {
            group = prefix;
            out += &format!("{prefix}\n");
        }
        out += &format!("  {:<width$} {}\n", c.name, c.description);
    }
    out + "\n"
}

/// `ValidateCmdInput`: the usage of a command run without its arguments
fn usage(c: &Command) -> String {
    let args: String = c.arguments.iter().map(|a| format!(" {a}")).collect();
    let opts: String = c.options.iter().map(|o| format!("  {o}\n")).collect();
    let head = if opts.is_empty() { "" } else { "\nOptions\n\n" };
    format!("\nCommand\n\n{}{args}\n{head}{opts}\n", c.name)
}

/// `EQ::Util::UUID::Generate().ToString()`, with the formatter's right padding of one hex digit
fn token() -> String {
    let mut b = [0u8; 16];
    rand::rng().fill_bytes(&mut b);
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h: Vec<String> = b.iter().map(|x| format!("{x:0<2x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        h[..4].concat(),
        h[4..6].concat(),
        h[6..8].concat(),
        h[8..10].concat(),
        h[10..].concat()
    )
}

/// The command in `args[0]` (or `-h`) against the login database of `dir`; the exit code.
pub async fn run(dir: &str, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-h" || a == "--help") {
        print!("{}", menu());
        return 0;
    }
    eq_log::init(eq_log::Platform::Login);
    let Some(c) = COMMANDS.iter().find(|c| c.name == args[0]) else {
        return 0;
    };
    let pos: Vec<&str> = args[1..]
        .iter()
        .map(String::as_str)
        .filter(|a| !a.starts_with('-'))
        .collect();
    if pos.len() < c.arguments.len() {
        print!("{}", usage(c));
        return 0;
    }
    let flag = |long: &str, short: &str| args.iter().any(|a| a == long || a == short);
    let Some(cfg) = std::fs::read_to_string(std::path::Path::new(dir).join("login.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .map(Config)
    else {
        elog!("cannot read {dir}/login.json");
        return 1;
    };
    let (db, opts) = (crate::db_of(&cfg), crate::opts_of(&cfg));
    let (user, pass) = (
        pos.first().copied().unwrap_or(""),
        pos.get(1).copied().unwrap_or(""),
    );
    match c.name {
        "login-user:check-credentials" => {
            let ok = auth::check_credentials(&db, &opts, user, pass).await != 0;
            log!("Credentials were {}", accepted(ok));
        }
        "login-user:check-external-credentials" => {
            let addr = cfg.str(
                "general",
                "eqemu_loginserver_address",
                "login.eqemulator.net:5999",
            );
            let ok = lspx::check_external(&addr, user, pass.as_bytes()).await != 0;
            log!("Credentials were {}", accepted(ok));
        }
        "login-user:create" => {
            let email = args
                .iter()
                .find_map(|a| a.strip_prefix("--email="))
                .unwrap_or("");
            match auth::create_login_server_account(&db, user, pass, email, "local", 0).await {
                0 => elog!("Failed to create local login account for user [{user}] !"),
                -1 => {}
                id => log!("Created local login account [{user}] id [{id}]"),
            }
        }
        "login-user:update-credentials" => {
            auth::update_credentials(&db, user, pass, "local").await;
        }
        "web-api-token:create" => {
            if !flag("--read", "-r") || !flag("--write", "-w") {
                log!("--read or --write must be set or both!");
                return 1;
            }
            let t = token();
            match db.insert_token(&t, true, true).await {
                Ok(id) if id > 0 => log!("Created Loginserver API token [{id}] [{t}]"),
                Ok(_) => {}
                Err(e) => elog!("[db] token insert failed: {e}"),
            }
        }
        "web-api-token:list" => match db.api_token_rows().await {
            Ok(rows) => {
                for (id, t, write, read) in rows {
                    log!(
                        "token id [{id}] [{t}] can_write [{}] can_read [{}]",
                        write as u8,
                        read as u8
                    );
                }
            }
            Err(e) => elog!("[db] token list failed: {e}"),
        },
        "world-admin:create" => {
            world_admin_create(
                &db,
                opts.mode,
                user,
                pass,
                pos.get(2).copied().unwrap_or(""),
            )
            .await;
        }
        "world-admin:update" => world_admin_update(&db, opts.mode, user, pass).await,
        "health:check-login" => {
            let port = cfg.int("client_configuration", "sod_port", 5999) as u16;
            log!(
                "[CLI] [HealthCheck] Response code [{}]",
                web::health_check_user_login(port).await
            );
        }
        _ => {}
    }
    0
}

fn accepted(ok: bool) -> &'static str {
    if ok { "accepted" } else { "not accepted" }
}

/// `AccountManagement::CreateLoginserverWorldAdminAccount`
pub async fn world_admin_create(db: &Db, mode: i32, user: &str, pass: &str, email: &str) -> bool {
    log!(
        "Attempting to create world admin account | username [{user}] encryption algorithm mode ({mode})"
    );
    if db
        .admin_by_name(user)
        .await
        .ok()
        .flatten()
        .is_some_and(|a| a.id > 0)
    {
        elog!("Attempting to create world admin account for user [{user}] but already exists!");
        return false;
    }
    let a = Admin {
        account_name: user.into(),
        account_password: crate::crypto::hash(user, pass.as_bytes(), mode),
        email: email.into(),
        registration_date: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64),
        ..Default::default()
    };
    match db.insert_admin(&a).await {
        Ok(id) if id > 0 => {
            log!("Account creation success for user [{user}] mode ({mode}) new admin id [{id}]");
            true
        }
        _ => {
            elog!("Failed to create world admin account account for user [{user}] !");
            false
        }
    }
}

/// `AccountManagement::UpdateLoginserverWorldAdminAccountPasswordByName`
pub async fn world_admin_update(db: &Db, mode: i32, user: &str, pass: &str) {
    let Some(mut a) = db
        .admin_by_name(user)
        .await
        .ok()
        .flatten()
        .filter(|a| a.id > 0)
    else {
        elog!("account_name [{user}] not found!");
        return;
    };
    a.account_password = crate::crypto::hash(user, pass.as_bytes(), mode);
    let ok = db.update_admin(&a).await.is_ok_and(|n| n > 0);
    log!(
        "account_name [{user}] status [{}]",
        if ok { "success" } else { "failed" }
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_sorted_and_found() {
        assert!(COMMANDS.windows(2).all(|w| w[0].name < w[1].name));
        assert!(is_command("login-user:create") && is_command("--help"));
        assert!(!is_command("C:\\server") && !is_command("."));
        let m = menu();
        assert!(m.contains("world-admin\n  world-admin:create"), "{m}");
        let u = usage(&COMMANDS[3]);
        assert!(u.contains("login-user:create {username} {password}") && u.contains("--email=*"));
    }

    #[test]
    fn token_has_the_uuid_shape() {
        for _ in 0..50 {
            let t = token();
            let parts: Vec<usize> = t.split('-').map(str::len).collect();
            assert_eq!(parts, [8, 4, 4, 4, 12], "{t}");
            assert!(t.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit()));
        }
    }

    /// The commands against scratch tables: create, check, update, a duplicate; admin create and update; a token
    #[tokio::test]
    async fn account_commands_against_scratch_tables() {
        crate::db::scratch::with_scratch(|db| async move {
            // a new account is always hashed with scrypt (EncryptPasswordFromContext's default mode), and
            // the check verifies with the configured mode: the two only agree at mode 14, the default
            let o = crate::Opts {
                mode: crate::crypto::MODE_SCRYPT,
                auto_create: false,
                unregistered_allowed: false,
                dev_test_bottom: false,
                special_bottom: false,
                lspx: None,
            };
            assert!(
                auth::create_login_server_account(&db, "zzuser", "pw1", "", "local", 0).await > 0
            );
            assert_eq!(
                auth::create_login_server_account(&db, "zzuser", "pw1", "", "local", 0).await,
                -1
            );
            assert!(auth::check_credentials(&db, &o, "zzuser", "pw1").await > 0);
            assert!(auth::update_credentials(&db, "zzuser", "pw2", "local").await);
            assert_eq!(auth::check_credentials(&db, &o, "zzuser", "pw1").await, 0);
            assert!(auth::check_credentials(&db, &o, "zzuser", "pw2").await > 0);

            assert!(world_admin_create(&db, 13, "zzadmin", "a1", "a@b.c").await);
            assert!(!world_admin_create(&db, 13, "zzadmin", "a1", "a@b.c").await);
            let before = db.admin_by_name("zzadmin").await.unwrap().unwrap();
            assert_eq!(before.email, "a@b.c");
            world_admin_update(&db, 13, "zzadmin", "a2").await;
            let after = db.admin_by_name("zzadmin").await.unwrap().unwrap();
            assert_ne!(before.account_password, after.account_password);
            assert!(crate::crypto::verify(
                "zzadmin",
                "a2",
                &after.account_password,
                13
            ));

            let id = db.insert_token(&token(), true, true).await.unwrap();
            assert!(id > 0);
            let rows = db.api_token_rows().await.unwrap();
            assert_eq!((rows.len(), rows[0].2, rows[0].3), (1, true, true));
        })
        .await;
    }
}
