//! `common/database/database_dump_service.cpp`: a dump of the database with `mysqldump`, compressed with
//! `tar` or `7z` when one of them is there. The commands run through the shell in the server folder, as
//! the C++ runs them in its working directory, so the files are the same ones: `login.my.cnf` (the
//! credentials, removed afterwards) and `backups/<database>-<date>[-<descriptor>].sql[.tar.gz|.zip]`.
//!
//! Differences from the C++, which logs a failed backup and goes on to migrate (data loss): a backup that
//! could not be made (no writable dump folder, no credentials file, no complete dump file) is `Fatal`, and
//! the credentials file lives in the dump folder (a sandboxed server only needs that one folder writable).
//!
//! The table lists of a partial dump come from the caller (`tables_to_dump`, `dump_descriptor`): the
//! C++ builds them from `DatabaseSchema`, which this crate does not carry.

use std::path::PathBuf;
use std::process::Command;

use crate::Fatal;

const DATABASE_DUMP_PATH: &str = "backups/";
const CREDENTIALS_FILE: &str = "login.my.cnf";

/// What `mysqldump` connects with (`server.database` or `server.content_database` of the config).
#[derive(Clone, Debug, Default)]
pub struct Connection {
    pub host: String,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub db: String,
}

/// `DatabaseDumpService`
#[derive(Clone, Debug, Default)]
pub struct DatabaseDumpService {
    /// the server folder
    pub dir: PathBuf,
    pub database: Connection,
    /// set when the config has a content database host
    pub content_database: Option<Connection>,
    pub dump_all_tables: bool,
    pub dump_with_compression: bool,
    pub dump_with_no_data: bool,
    pub dump_table_lock: bool,
    pub dump_output_to_console: bool,
    pub dump_drop_table_syntax_only: bool,
    pub dump_static_instance_data: bool,
    /// the dump is of the content tables: it reads the content database when there is one
    pub dump_content_tables: bool,
    /// the tables of a dump that is not of all tables, separated by spaces
    pub tables_to_dump: String,
    /// `-player`, `-system` ... appended to the file name
    pub dump_descriptor: String,
    /// (`SetDumpPath`) empty = `backups/`
    pub dump_path: String,
}

impl DatabaseDumpService {
    pub fn new(dir: PathBuf, database: Connection) -> DatabaseDumpService {
        DatabaseDumpService {
            dir,
            database,
            ..Default::default()
        }
    }

    /// `Process::execute`: the command's output, stdout and stderr together.
    fn execute(&self, cmd: &str) -> String {
        let command = format!("{cmd} 2>&1");
        // popen: the text goes to the shell as it is
        #[cfg(windows)]
        let mut c = {
            use std::os::windows::process::CommandExt;
            let mut c = Command::new("cmd");
            c.raw_arg("/C").raw_arg(&command);
            c
        };
        #[cfg(not(windows))]
        let mut c = {
            let mut c = Command::new("sh");
            c.arg("-c").arg(&command);
            c
        };
        match c.current_dir(&self.dir).output() {
            Ok(o) => String::from_utf8_lossy(&o.stdout).into_owned(),
            Err(_) => "ERROR".into(),
        }
    }

    /// `GetMySQLVersion`
    pub fn get_mysql_version(&self) -> String {
        crate::trim(&self.execute("mysql --version")).to_string()
    }

    /// `IsMySQLInstalled`
    pub fn is_mysql_installed(&self) -> bool {
        let v = self.get_mysql_version();
        v.contains("mysql") && (v.contains("Ver") || v.contains("from"))
    }

    /// `IsTarAvailable`
    pub fn is_tar_available(&self) -> bool {
        self.execute("tar --version").contains("GNU tar")
    }

    /// `Is7ZipAvailable`
    pub fn is_7zip_available(&self) -> bool {
        self.execute("7z --help").contains("7-Zip")
    }

    /// `HasCompressionBinary`
    pub fn has_compression_binary(&self) -> bool {
        self.is_tar_available() || self.is_7zip_available()
    }

    /// The connection the dump reads: the content database for a dump of the content tables when the
    /// config has one, else the main database.
    fn source(&self) -> &Connection {
        match (&self.content_database, self.dump_content_tables) {
            (Some(c), true) => c,
            _ => &self.database,
        }
    }

    /// `GetBaseMySQLDumpCommand`
    fn base_mysqldump_command(&self, cnf: &str) -> String {
        format!("mysqldump --defaults-extra-file={cnf} {}", self.source().db)
    }

    /// `GetSetDumpPath`
    fn set_dump_path(&self) -> &str {
        if self.dump_path.is_empty() {
            DATABASE_DUMP_PATH
        } else {
            &self.dump_path
        }
    }

    /// `BuildCredentialsFile`
    fn build_credentials_file(&self, cnf: &str) -> Result<(), Fatal> {
        let c = self.source();
        let text = format!(
            "[mysqldump]\nuser={}\npassword={}\nhost={}\nport={}\ndefault-character-set=utf8\n",
            c.username, c.password, c.host, c.port
        );
        std::fs::write(self.dir.join(cnf), text).map_err(|e| {
            eq_log::error!("Failed to open credentials file for writing");
            eq_log::error!("{e}");
            Fatal(format!(
                "Database dump failed: credentials file [{cnf}]: {e}"
            ))
        })
    }

    /// `RemoveCredentialsFile`
    fn remove_credentials_file(&self, cnf: &str) {
        let f = self.dir.join(cnf);
        if f.exists()
            && let Err(e) = std::fs::remove_file(&f)
        {
            eq_log::error!("std::filesystem::remove err [{e}]");
        }
    }

    /// `RemoveSqlBackup`
    fn remove_sql_backup(&self, file_with_path: &str, cnf: &str) {
        let f = self.dir.join(format!("{file_with_path}.sql"));
        if f.exists()
            && let Err(e) = std::fs::remove_file(&f)
        {
            eq_log::error!("std::filesystem::remove err [{e}]");
        }
        self.remove_credentials_file(cnf);
    }

    /// `DatabaseDump`. `Fatal` when `mysqldump` reports an error: the C++ ends the process there, "to
    /// prevent data loss on behalf of the server operator".
    pub fn database_dump(&self) -> Result<(), Fatal> {
        if !self.is_mysql_installed() {
            eq_log::error!(
                "MySQL is not installed; Please check your PATH for a valid MySQL installation"
            );
            return Err(Fatal("Database dump failed: mysql is not installed".into()));
        }
        let to_console = self.dump_output_to_console || self.dump_drop_table_syntax_only;
        if to_console {
            eq_log::instance().silence_console();
        }
        eq_log::info!("MySQL installed [{}]", self.get_mysql_version());
        eq_log::info!(
            "Database [{}] Host [{}] Username [{}]",
            self.database.db,
            self.database.host,
            self.database.username
        );

        let mut options = String::from(
            "--allow-keywords --extended-insert --max-allowed-packet=1G --net-buffer-length=32704",
        );
        if self.dump_with_no_data {
            options.push_str(" --no-data");
        }
        if !self.dump_table_lock {
            options.push_str(" --skip-lock-tables");
        }
        let mut tables_to_dump = String::new();
        let mut file_name = format!("{}-{}", self.database.db, dump_date());
        if !self.dump_all_tables {
            tables_to_dump.push_str(&self.tables_to_dump);
            file_name.push_str(&self.dump_descriptor);
        }
        if self.dump_static_instance_data {
            tables_to_dump.push_str("instance_list");
            options.push_str(
                " --no-create-info --where=\"instance_list.is_global > 0 and instance_list.never_expires > 0\"",
            );
        }
        let path = self.set_dump_path();
        let file_with_path = format!("{path}{file_name}");

        // a dump to stdout has no file
        let pipe_file = if to_console {
            String::new()
        } else {
            format!(" > {file_with_path}.sql")
        };
        if !to_console && !self.dir.join(path).exists() {
            std::fs::create_dir_all(self.dir.join(path)).map_err(|e| {
                eq_log::error!("Cannot create the dump folder [{path}]: {e}");
                Fatal(format!("Database dump failed: dump folder [{path}]: {e}"))
            })?;
        }
        // the dump folder holds the credentials too (only it has to be writable); a dump to the console
        // has no folder, so the file stays in the server folder as in the C++
        let cnf = if to_console {
            CREDENTIALS_FILE.to_string()
        } else {
            format!("{path}{CREDENTIALS_FILE}")
        };

        if self.dump_drop_table_syntax_only {
            for table in tables_to_dump.split(' ') {
                println!("DROP TABLE IF EXISTS `{table}`;");
            }
            if tables_to_dump.is_empty() {
                eprintln!("No tables were specified");
            }
            return Ok(());
        }
        let execute_command = format!(
            "{} {} {} {}",
            self.base_mysqldump_command(&cnf),
            options,
            tables_to_dump,
            pipe_file
        );
        eq_log::info!("Backing up database [{execute_command}]");
        eq_log::info!("This can take a few minutes depending on the size of your database");
        eq_log::info!("LOADING... PLEASE WAIT...");
        self.build_credentials_file(&cnf)?;
        let execution_result = self.execute(&execute_command);
        if !execution_result.is_empty() && to_console {
            print!("{execution_result}");
        }

        if !pipe_file.is_empty() {
            let fail = |why: String| {
                eq_log::error!("{why}");
                eq_log::error!(
                    "Database dump failed. Correct the error before continuing or trying again"
                );
                eq_log::error!("This is to prevent data loss on behalf of the server operator");
                self.remove_sql_backup(&file_with_path, &cnf);
                Fatal(format!("Database dump failed: {why}"))
            };
            let contents =
                std::fs::read(self.dir.join(format!("{file_with_path}.sql"))).map_err(|e| {
                    fail(format!(
                        "{file_with_path}.sql: {e}; {}",
                        execution_result.trim()
                    ))
                })?;
            let text = String::from_utf8_lossy(&contents);
            if let Some(line) = text.split('\n').find(|l| l.contains("mysqldump:")) {
                return Err(fail(line.to_string()));
            }
            // mysqldump ends a complete dump with this comment
            if !text.contains("-- Dump completed") {
                return Err(fail(format!("{file_with_path}.sql is incomplete")));
            }
        }

        if !tables_to_dump.is_empty() {
            eq_log::info!("Dumping Tables [{}]", crate::trim(&tables_to_dump));
        }
        eq_log::info!("Database dump created at [{file_with_path}.sql]");

        if self.dump_with_compression && !to_console {
            if self.is_tar_available() {
                eq_log::info!("Compression requested. Compressing dump [{file_with_path}.sql]");
                self.execute(&format!(
                    "tar -zcvf {file_with_path}.tar.gz -C {path} {file_name}.sql"
                ));
                self.finish_compression(&file_with_path, "tar.gz", &cnf);
            } else if self.is_7zip_available() {
                eq_log::info!("Compression requested. Compressing dump [{file_with_path}.sql]");
                self.execute(&format!(
                    "7z a -t7z {file_with_path}.zip {file_with_path}.sql"
                ));
                self.finish_compression(&file_with_path, "zip", &cnf);
            } else {
                eq_log::warn!("Compression requested but binary not found... Skipping...");
            }
        }

        self.remove_credentials_file(&cnf);
        Ok(())
    }

    /// The `.sql` is removed only when the archive exists; the C++ removes it and says "created" anyway.
    fn finish_compression(&self, file_with_path: &str, ext: &str, cnf: &str) {
        let made = std::fs::metadata(self.dir.join(format!("{file_with_path}.{ext}")))
            .is_ok_and(|m| m.len() > 0);
        if made {
            eq_log::info!("Compressed dump created at [{file_with_path}.{ext}]");
            self.remove_sql_backup(file_with_path, cnf);
        } else {
            eq_log::error!("Compression failed; the dump stays at [{file_with_path}.sql]");
        }
    }
}

/// `GetDumpDate`: `%Y-%m-%d` of the log's clock (`[%m-%d-%Y %H:%M:%S]`).
fn dump_date() -> String {
    let t = eq_log::time_stamp();
    format!("{}-{}-{}", &t[7..11], &t[1..3], &t[4..6])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dump folder that cannot be made (a file is in its way) is `Fatal`, never "dump created".
    #[test]
    fn a_dump_that_cannot_be_written_is_fatal() {
        let dir = std::env::temp_dir().join(format!("eqdump_fatal_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("backups"), "a file, not a folder").unwrap();
        let mut s = DatabaseDumpService::new(dir.clone(), Connection::default());
        s.dump_all_tables = true;
        assert!(s.database_dump().is_err());
        assert!(!dir.join("login.my.cnf").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_dump_date_is_year_month_day() {
        let d = dump_date();
        let p: Vec<&str> = d.split('-').collect();
        assert_eq!(p.len(), 3, "{d}");
        assert!(p[0].len() == 4 && p[1].len() == 2 && p[2].len() == 2, "{d}");
        assert!(
            p.iter().all(|x| x.chars().all(|c| c.is_ascii_digit())),
            "{d}"
        );
        assert!((1..=12).contains(&p[1].parse::<u32>().unwrap()), "{d}");
    }
}
