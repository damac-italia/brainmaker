// SPDX-License-Identifier: GPL-3.0-or-later

//! The `self-update` command: checks the software manifest and replaces this build.

use crate::cli::{Args, Flag};
use crate::config::Config;
use crate::diagnostics;
use crate::selfupdate::{self, UpdateError};

pub(crate) fn self_update(
    config: &Config,
    args: &Args,
    log: &dyn Fn(&str),
    run: &mut diagnostics::Run,
) -> Result<(), UpdateError> {
    use diagnostics::Code;

    log("Checking the published software version.");
    let check = selfupdate::check(config)?;

    match check {
        selfupdate::Check::UpToDate {
            version,
            platform,
            build,
        } => {
            log(&format!(
                "brainmaker {version} is the newest published build."
            ));
            // Before the line for the run log: a failed repair is recorded as a
            // failed update only when the run holds no line yet.
            if let (Some(build), false, false) =
                (&build, args.has(Flag::Check), args.has(Flag::Force))
            {
                selfupdate::repair_installed_copy(config, build, log)?;
            }
            if !args.has(Flag::Force) || args.has(Flag::Check) {
                run.did_for(Code::UpdateCurrent, &version);
            }
            if !args.has(Flag::Force) {
                return Ok(());
            }
            if args.has(Flag::Check) {
                log("--check was given, so nothing was installed.");
                return Ok(());
            }
            let Some(build) = build else {
                return Err(UpdateError::NoBuildToReinstall { version, platform });
            };
            log(&format!("--force was given, so {version} is reinstalled."));
            let replaced = selfupdate::apply(config, &version, &build, log)?;
            run.did_for(Code::UpdateInstalled, &version);
            log(&format!(
                "Replaced {} with version {version}.",
                replaced.display()
            ));
            Ok(())
        }
        selfupdate::Check::NewerElsewhere {
            latest,
            platform,
            offered,
        } => {
            run.did_for(Code::UpdateNoBuild, &latest);
            Err(UpdateError::NoBuild {
                version: latest,
                platform,
                offered,
            })
        }
        selfupdate::Check::Newer {
            latest,
            platform,
            build,
        } => {
            log(&format!(
                "Version {latest} is published for {platform}. This binary is {}.",
                selfupdate::CURRENT_VERSION
            ));

            if args.has(Flag::Check) {
                run.did_for(Code::UpdateAvailable, &latest);
                log("--check was given, so nothing was installed.");
                return Ok(());
            }

            let replaced = selfupdate::apply(config, &latest, &build, log)?;
            run.did_for(Code::UpdateInstalled, &latest);
            log(&format!(
                "Replaced {} with version {latest}.",
                replaced.display()
            ));
            Ok(())
        }
    }
}
