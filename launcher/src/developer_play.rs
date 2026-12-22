//! Applying account or unsigned-developer sessions to GUI Play, on the start's thread: what the
//! window knew when Play was pressed ([`Plan`]) and the owner gate's answer make the game's
//! command, and the window hears back once, when the game can start.
use super::*;
use horizon_launcher::backend::PlayFound;

/// What Play takes from the window when it is pressed.
pub(crate) struct Plan {
    pub(crate) tag: String,
    pub(crate) instance_id: Option<String>,
    /// A pack's Play button plays that pack; Play plays the selected instance.
    pub(crate) pack: Option<std::path::PathBuf>,
    pub(crate) joining: Option<String>,
    pub(crate) quick_play: Option<(&'static str, String)>,
}

/// What turns the game's command into the instance's, on the start's thread.
pub(crate) type Profile = Box<dyn FnOnce(&mut std::process::Command) -> Result<(), String> + Send>;

/// The game's command past the gate, before the instance's profile is applied to it.
pub(crate) struct Ready {
    pub(crate) cmd: std::process::Command,
    pub(crate) launch: horizon_launcher::launch::Launch,
    pub(crate) profile: Profile,
    pub(crate) run: Option<String>,
}

/// Session outcome passed from the launch worker to [`command`].
pub(crate) enum Session {
    Owner(account::GameSession),
    Offline { reason: Option<String> },
    DeveloperOffline,
}

/// The game's command for `plan` with the resolved `session`; what the window shows and
/// keeps goes in `found`. An error is what the window says instead of starting.
pub(crate) fn command(
    plan: Plan,
    session: Session,
    found: &mut PlayFound,
) -> Result<Ready, String> {
    let Plan {
        tag,
        instance_id,
        pack,
        joining,
        quick_play,
    } = plan;
    let mut cmd = backend::client_command(&tag);
    match session {
        Session::Owner(account::GameSession {
            file,
            offline,
            env,
            recheck,
        }) => {
            found.owner = Some(true);
            found.recheck = recheck;
            if let Some(file) = file {
                cmd.arg("--session-file").arg(file);
            }
            cmd.envs(env);
            // Still play, offline, and say why.
            found.notice = match offline {
                Some(e) => Some(trf("Playing offline: {reason}", &[("reason", &e)])),
                None => account::take_unsaved(),
            };
        }
        Session::Offline { reason } => {
            cmd.env_remove("HORIZON_SESSION_FILE")
                .env_remove("HORIZON_ACCOUNT_SESSIONS");
            found.notice = reason.map(|why| trf("Playing offline: {reason}", &[("reason", &why)]));
        }
        Session::DeveloperOffline => {
            horizon_launcher::developer_offline::require_capability(&tag)?;
            horizon_launcher::developer_offline::mark(&mut cmd);
            found.notice = Some(tr(horizon_launcher::developer_offline::NOTICE).into());
        }
    }
    let instance = match (&pack, instance_id.as_deref()) {
        (Some(work), _) => instances::pack_for_launch(work),
        (None, Some(id)) => instances::for_launch_id(id),
        (None, None) => {
            Err(tr("This instance no longer exists. Choose another instance to play.").into())
        }
    }
    .and_then(|instance| {
        if instance.resolve_version(None)? != tag {
            return Err(tr("The instance's version changed. Press Play again.").into());
        }
        Ok(instance)
    });
    let instance = match instance {
        Ok(instance) => instance,
        Err(e) => {
            account::discard_unread_sessions();
            return Err(e);
        }
    };
    let run = Some(instance.id.clone());
    // What follows the profile's own arguments, in the same order: the player's extra
    // arguments come last, to add to the launcher's or override them.
    let mut after = std::process::Command::new("");
    if let Some(code) = joining {
        if let Err(e) = backend::join_friend(&mut after, &code) {
            found.notice = Some(e);
        }
    }
    if let Some((flag, value)) = quick_play {
        after.arg(flag).arg(value);
    }
    backend::append_game_args(&mut after);
    let after: Vec<_> = after.get_args().map(ToOwned::to_owned).collect();
    // Last, around every argument: the instance's pre-launch command, wrapper and variables.
    found.vars = instance.vars(cmd.get_program());
    let vars = found.vars.clone();
    let launch = instance.launch.clone();
    // A pack's carried mods are read whole for its profile.
    let profile = move |cmd: &mut std::process::Command| {
        match &pack {
            Some(work) => horizon_launcher::modpacks::apply_profile(cmd, work)?,
            None => instances::apply(cmd, &instance)?,
        }
        cmd.args(after);
        cmd.envs(vars.iter().map(|(k, v)| (k, v)));
        Ok(())
    };
    Ok(Ready {
        cmd,
        launch,
        profile: Box::new(profile),
        run,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An offline session passes session setup without claiming ownership or opening the sign-in
    /// gate, preserving an explicit offline reason when a signed-in account could not be used.
    #[test]
    fn offline_session_proceeds_without_marking_owner() {
        let mut found = PlayFound::default();
        let plan = Plan {
            tag: "nightly-2026-11-19".into(),
            instance_id: None,
            pack: None,
            joining: None,
            quick_play: None,
        };
        let err = command(
            plan,
            Session::Offline {
                reason: Some("no account".into()),
            },
            &mut found,
        )
        .err()
        .expect("missing instance should fail after session setup");
        assert_eq!(
            err,
            tr("This instance no longer exists. Choose another instance to play.")
        );
        assert_eq!(found.owner, None);
        assert_eq!(found.notice.as_deref(), Some("Playing offline: no account"));
    }
}
