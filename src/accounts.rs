//! Root composition of Accounts with Access: these Store methods write both owners'
//! records, so they stay here until Access has its own host crate.
//! Accounts-only storage lives in `webagent_accounts_host::AccountsStore`.
use crate::store::Store;
use crate::store::StoreRootExt;
use anyhow::Result;
use webagent_accounts_host::AccountsStore;

/// Host recovery command for a locked-out administrator: `webagent-v3 --recover-admin`, run
/// by the user on the server (`sudo docker exec -it webagent-dev-v3 <app binary> --recover-admin`).
/// It asks for a new password twice without echo, writes it through the one account writer
/// (new generation: every administrator sign-in ends), removes the administrator's second
/// factors and prints one line naming the administrator's username (someone may have changed
/// it). Not an HTTP route.
pub async fn recover_admin() -> Result<()> {
    use std::io::IsTerminal;
    anyhow::ensure!(
        std::io::stdin().is_terminal(),
        "Run this in a terminal (docker exec -it); nothing changed"
    );
    let first = read_hidden("New administrator password: ")?;
    let second = read_hidden("Type it again: ")?;
    anyhow::ensure!(first == second, "The two passwords differ; nothing changed");
    // No agent's database: a damaged one must not keep the administrator out, and it is opened
    // only after the check at start.
    // Nor does it ever move the accounts.
    let store = Store::open_moving(&webagent_configuration::paths::state(), false).await?;
    let username = recover_admin_with(&store, first).await?;
    println!("{}", recovered_line(&username));
    Ok(())
}

/// The one line `--recover-admin` prints: the username to sign in with, nothing secret.
pub(crate) fn recovered_line(username: &str) -> String {
    format!(
        "Done; sign in as {username}. Every sign-in of the administrator ended and its second \
         factors were removed"
    )
}

/// The recovery itself: the administrator account gets `password` and a new generation, and
/// loses its second factors. Answers the administrator's username.
pub(crate) async fn recover_admin_with(store: &Store, password: String) -> Result<String> {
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
    repo.remove_second_factors("admin").await?;
    Ok(account["username"].as_str().unwrap_or("admin").to_owned())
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
