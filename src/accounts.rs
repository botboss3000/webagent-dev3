//! Root composition of Accounts with Access: these Store methods write both owners'
//! records, so they stay here until Access has its own host crate.
//! Accounts-only storage lives in `webagent_accounts_host::AccountsStore`.
use crate::store::Store;
use anyhow::Result;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
impl Store {
    pub async fn init_accounts(&self) -> Result<()> {
        self.accounts_repository().initialize().await?;
        // Each account row's never-reused instance (revision vector), once `user_accounts`
        // exists.
        webagent_storage::revisions::install_accounts(&self.app_pool).await?;
        self.access_repository()
            .initialize_authorization_tables()
            .await?;
        self.accounts_repository().import_original_admin().await?;
        self.access_repository().migrate_access_v1().await?;
        self.access_repository().migrate_tiers_v2().await
    }
    pub async fn create_admin_account(
        &self,
        name: &str,
        hash: &str,
        generation: &str,
    ) -> Result<()> {
        let mut tx = self.app_pool.begin().await?;
        self.accounts_repository()
            .create_admin_in(
                &mut tx,
                name,
                hash,
                generation,
                crate::access::initial_admin_access(),
            )
            .await?;
        self.access_repository()
            .bootstrap_admin_membership_in(&mut tx)
            .await?;
        tx.commit().await?;
        self.access_repository().migrate_access_v1().await
    }
    pub(crate) async fn init_access_policy(&self) -> Result<()> {
        // The live policy (a checkout-relative path) always exists; fixtures may lack theirs.
        let path = self.access_policy_path();
        if path.is_relative() || path.exists() {
            self.read_access_policy()?;
            return Ok(());
        }
        let legacy = self.get("auth:registration_policy").await?;
        self.access_repository().init_access_policy(legacy.as_ref())
    }
    #[cfg(test)]
    pub(crate) fn set_registration_policy(&self, registration: &str) -> Result<()> {
        self.access_repository()
            .set_registration_policy(registration)
    }
    pub(crate) fn set_registration_policy_revision(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> Result<()> {
        self.access_repository()
            .set_registration_policy_revision(registration, expected)
    }
}

/// Host recovery command for a locked-out administrator: `webagent-v3 --recover-admin`, run
/// by the user on the server (`sudo docker exec -it webagent-dev-v3 <app binary> --recover-admin`).
/// It asks for a new password twice without echo, writes it through the one account writer
/// (new generation: every administrator sign-in ends), removes the administrator's second
/// factors and prints one line. Not an HTTP route.
pub async fn recover_admin() -> Result<()> {
    use std::io::IsTerminal;
    anyhow::ensure!(
        std::io::stdin().is_terminal(),
        "Run this in a terminal (docker exec -it); nothing changed"
    );
    let first = read_hidden("New administrator password: ")?;
    let second = read_hidden("Type it again: ")?;
    anyhow::ensure!(first == second, "The two passwords differ; nothing changed");
    let store = Store::open(&webagent_configuration::paths::state()).await?;
    recover_admin_with(&store, first).await?;
    println!("Done; every sign-in of admin ended and its second factors were removed");
    Ok(())
}

/// The recovery itself: the administrator account gets `password` and a new generation, and
/// loses its second factors.
pub(crate) async fn recover_admin_with(store: &Store, password: String) -> Result<()> {
    anyhow::ensure!(
        webagent_accounts::password_length_ok(&password),
        "The password must be at least 8 characters; nothing changed"
    );
    let repo = store.accounts_repository();
    let account = repo
        .account_state("admin")
        .await?
        .ok_or_else(|| anyhow::anyhow!("No administrator account; use first-run setup"))?;
    let generation = account["generation"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let hash = webagent_accounts::hash_password(password).await?;
    repo.replace_user_password(
        "admin",
        &generation,
        &hash,
        &uuid::Uuid::new_v4().to_string(),
    )
    .await?;
    // A lost authenticator is the usual reason to be locked out: remove the second factors too.
    repo.remove_second_factors("admin").await
}

/// One line from the terminal with echo off (`stty -echo` around the read).
fn read_hidden(prompt: &str) -> Result<String> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    eprint!("{prompt}");
    std::io::stderr().flush()?;
    let stty = |flag: &str| {
        Command::new("stty")
            .arg(flag)
            .stdin(Stdio::inherit())
            .status()
            .is_ok_and(|status| status.success())
    };
    anyhow::ensure!(
        stty("-echo"),
        "Cannot turn off echo in this terminal; nothing changed"
    );
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    stty("echo");
    eprintln!();
    read?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}
