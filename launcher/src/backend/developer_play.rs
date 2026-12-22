//! Account and unsigned-developer policy for CLI Play.
use super::*;

/// [`client`], playing as `who` for this launch only (`play --account`).
pub fn client_as(tag: &str, who: Option<&str>) -> Result<Command, String> {
    Ok(client_as_with_recheck(tag, who)?.0)
}

/// [`client_as`] with the account to recheck once the game runs (its kept ownership answer
/// started it, [`account::GameSession::recheck`]): the caller runs it only after the command
/// spawned, so a start that never happens asks nothing.
pub fn client_as_with_recheck(
    tag: &str,
    who: Option<&str>,
) -> Result<(Command, Option<String>), String> {
    if let Some(error) = game_architecture_launch_error(tag) {
        return Err(error);
    }
    let sign_in_step = PlayStepTimer::start("reading the sign-in");
    let hint = |refused: String| format!("{refused} {}", crate::i18n::tr(SIGN_IN_HINT));
    enum StartSession {
        DeveloperOffline,
        Owner(account::GameSession),
        Offline { reason: Option<String> },
    }
    let session = if crate::developer_offline::enabled(tag) && who.is_none() {
        match crate::developer_offline::require_capability(tag) {
            Ok(()) => {
                sign_in_step.done_with("offline");
                StartSession::DeveloperOffline
            }
            Err(e) => {
                sign_in_step.failed(PlayStepFailure::Unavailable);
                return Err(e);
            }
        }
    } else if let Some(who) = who {
        match account::session_for_game_as(&game_home(), who) {
            Ok(session) => {
                sign_in_step.done();
                StartSession::Owner(session)
            }
            Err(refused) => {
                sign_in_step.failed(PlayStepFailure::Account);
                return Err(hint(refused));
            }
        }
    } else {
        match account::session_for_horizon(&game_home()) {
            account::LaunchSession::Owner(session) => {
                sign_in_step.done();
                StartSession::Owner(session)
            }
            account::LaunchSession::Offline { reason } => {
                sign_in_step.done_with("offline");
                StartSession::Offline { reason }
            }
        }
    };
    let prepared_step = PlayStepTimer::start("checking prepared files");
    if let Err(e) = need_prepared(tag) {
        prepared_step.failed(PlayStepFailure::Unavailable);
        account::discard_unread_sessions();
        return Err(e);
    }
    prepared_step.done();
    let assets_step = PlayStepTimer::start("checking the game's assets");
    complete_assets(tag);
    assets_step.done();
    let index_step = PlayStepTimer::start("syncing the registry index");
    crate::browser::horizon::before_play(&game_home());
    index_step.done();
    let mut cmd = client_command(tag);
    let mut recheck = None;
    match session {
        StartSession::Owner(session) => {
            recheck = session.recheck;
            if let Some(file) = session.file {
                cmd.arg("--session-file").arg(file);
            }
            cmd.envs(session.env);
            if let Some(e) = session.offline {
                eprintln!(
                    "{}",
                    crate::i18n::trf("Playing offline: {reason}", &[("reason", &e)])
                );
            }
            if let Some(e) = account::take_unsaved() {
                eprintln!("{e}");
            }
        }
        StartSession::Offline { reason } => {
            cmd.env_remove("HORIZON_SESSION_FILE")
                .env_remove("HORIZON_ACCOUNT_SESSIONS");
            match reason {
                Some(why) => eprintln!(
                    "{}",
                    crate::i18n::trf("Playing offline: {reason}", &[("reason", &why)])
                ),
                None => eprintln!(
                    "{}",
                    crate::i18n::tr("Playing offline: no Microsoft account signed in.")
                ),
            }
        }
        StartSession::DeveloperOffline => {
            crate::developer_offline::mark(&mut cmd);
            eprintln!("{}", crate::i18n::tr(crate::developer_offline::NOTICE));
        }
    }
    append_game_args(&mut cmd);
    Ok((cmd, recheck))
}
