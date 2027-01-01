use crate::api::github::GitHubApi;
use crate::api::zulip::ZulipApi;
use crate::data::Data;
use crate::schema::{
    Bot, BypassApp, Email, MergeQueueMethod, Pages, Permissions, Repo, RepoPermission, Team,
    TeamKind, TeamList, TeamPeople, ZulipMember,
};
use anyhow::{Context as _, Error, bail};
use log::{error, warn};
use regex::Regex;
use std::collections::hash_map::{Entry, HashMap};
use std::collections::{BTreeSet, HashSet};

macro_rules! checks {
    ($($f:ident,)*) => {
        &[$(
            Check {
                f: $f,
                name: stringify!($f)
            }
        ),*]
    }
}

macro_rules! async_checks {
    ($($f:ident,)*) => {
        [$(
            Check {
                f: Box::pin($f),
                name: stringify!($f)
            }
        ),*]
    }
}

#[allow(clippy::type_complexity)]
static CHECKS: &[Check<fn(&Data, &mut Vec<String>)>] = checks![
    validate_name_prefixes,
    validate_subteam_of,
    validate_team_leads,
    validate_team_members,
    validate_team_gws_group,
    validate_duplicate_team_entries,
    validate_alumni,
    validate_active_teams,
    validate_archived_teams,
    validate_inactive_members,
    validate_list_email_addresses,
    validate_list_extra_people,
    validate_list_extra_teams,
    validate_list_addresses,
    validate_people_addresses,
    validate_people_gws,
    validate_people_hardware_keys_ownership,
    validate_duplicate_permissions,
    validate_permissions,
    validate_rfcbot_labels,
    validate_rfcbot_exclude_members,
    validate_team_names,
    validate_github_teams,
    validate_zulip_stream_name,
    validate_subteam_of_required,
    validate_unique_zulip_groups,
    validate_zulip_group_ids,
    validate_zulip_group_extra_people,
    validate_unique_zulip_streams,
    validate_unique_zulip_user_ids,
    validate_present_zulip_id,
    validate_zulip_id_allowlist,
    validate_zulip_stream_ids,
    validate_zulip_stream_extra_people,
    validate_repos,
    validate_archived_repos,
    validate_rulesets,
    validate_environments,
    validate_pages,
    validate_trusted_publishing,
    validate_member_roles,
    validate_admin_access,
    validate_website,
];

struct Check<F> {
    f: F,
    name: &'static str,
}

pub(crate) async fn validate(data: &Data, strict: bool, skip: &[&str]) -> Result<(), Error> {
    let mut errors = Vec::new();

    for check in CHECKS {
        if skip.contains(&check.name) {
            warn!("skipped check: {}", check.name);
            continue;
        }

        (check.f)(data, &mut errors);
    }

    let github = GitHubApi::new();
    if let Err(err) = github.require_auth() {
        if strict {
            return Err(err);
        } else {
            warn!(
                "couldn't perform checks relying on the GitHub API, some errors will not be detected"
            );
            warn!("cause: {err}");
        }
    } else {
        let github_checks = async_checks!(validate_github_usernames,);
        for check in github_checks {
            if skip.contains(&check.name) {
                warn!("skipped check: {}", check.name);
                continue;
            }

            (check.f)(data, &github, &mut errors).await;
        }
    }

    let zulip = ZulipApi::new();
    if let Err(err) = zulip.require_auth() {
        warn!("couldn't perform checks relying on the Zulip API, some errors will not be detected");
        warn!("cause: {err}");
    } else {
        let zulip_checks = async_checks!(validate_zulip_users,);
        for check in zulip_checks {
            if skip.contains(&check.name) {
                warn!("skipped check: {}", check.name);
                continue;
            }

            (check.f)(data, &zulip, &mut errors).await;
        }
    }

    if !errors.is_empty() {
        errors.sort();
        errors.dedup_by(|a, b| a == b);

        for err in &errors {
            error!("validation error: {err}");
        }

        bail!("{} validation errors found", errors.len());
    }

    Ok(())
}

/// Ensure working group names start with `wg-`
fn validate_name_prefixes(data: &Data, errors: &mut Vec<String>) {
    fn ensure_prefix(
        team: &Team,
        kind: TeamKind,
        prefix: &str,
        exceptions: &[&str],
    ) -> Result<(), Error> {
        if exceptions.contains(&team.name()) {
            return Ok(());
        }
        if team.kind() == kind && !team.name().starts_with(prefix) {
            bail!(
                "{} `{}`'s name doesn't start with `{}`",
                kind,
                team.name(),
                prefix,
            );
        } else if team.kind() != kind && team.name().starts_with(prefix) {
            bail!(
                "{} `{}` seems like a {} (since it has the `{}` prefix)",
                team.kind(),
                team.name(),
                kind,
                prefix,
            );
        }
        Ok(())
    }
    wrapper(data.teams(), errors, |team, _| {
        ensure_prefix(team, TeamKind::WorkingGroup, "wg-", &["wg-leads"])?;
        ensure_prefix(
            team,
            TeamKind::ProjectGroup,
            "project-",
            &["project-group-leads"],
        )?;
        Ok(())
    });
}

/// Ensure `subteam-of` points to an existing team
fn validate_subteam_of(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |mut team, _| {
        let mut visited = Vec::new();
        while let Some(parent) = team.subteam_of() {
            visited.push(team.name());

            if visited.contains(&parent) {
                bail!(
                    "team `{parent}` is a subteam of itself: {} => {parent}",
                    visited.join(" => "),
                );
            }

            let Some(parent) = data.team(parent) else {
                bail!(
                    "the parent of team `{}` doesn't exist: `{}`",
                    team.name(),
                    parent,
                );
            };

            team = parent;
        }
        Ok(())
    });
}

/// Ensure team leaders are part of the teams they lead
fn validate_team_leads(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        let members = team.members(data)?;
        wrapper(team.leads().iter(), errors, |lead, _| {
            if !members.contains(lead) {
                bail!(
                    "`{}` leads team `{}`, but is not a member of it",
                    lead,
                    team.name()
                );
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure team members are people
fn validate_team_members(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.members(data)?.iter(), errors, |member, _| {
            if data.person(member).is_none() {
                bail!(
                    "person `{}` is member of team `{}` but doesn't exist",
                    member,
                    team.name()
                );
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure that teams mapped to Google Groups have all Google Workspace (GWS) accounts already provisioned
fn validate_team_gws_group(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.members(data)?.iter(), errors, |member, _| {
            if let Some(person) = data.person(member)
                && let Some(true) = team.google_workspace_saml_group()
                && person.google_workspace().is_none()
            {
                bail!(
                    "team `{}` defines a google group but `{}` account is not on google workspace",
                    team.name(),
                    member,
                );
            }

            Ok(())
        });
        Ok(())
    });
}

/// Helper for checking duplicates in a list
fn check_duplicates<'a, I>(team_name: &str, label: &str, items: I) -> Result<(), Error>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut seen = HashSet::new();
    let mut duplicates = HashSet::new();

    for item in items {
        if !seen.insert(item) {
            duplicates.insert(item);
        }
    }

    if !duplicates.is_empty() {
        let dup_list: Vec<&str> = duplicates.into_iter().collect();
        bail!(
            "team `{}` has duplicate {}: {}",
            team_name,
            label,
            dup_list.join(", ")
        );
    }

    Ok(())
}

/// Ensure no duplicate entries in team leads, members and alumni
/// Also ensures that there are no duplicates *across* members and alumni.
fn validate_duplicate_team_entries(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        // Check leads for duplicates
        if let Err(e) = check_duplicates(
            team.name(),
            "leads",
            team.explicit_leads().iter().map(|s| s.as_str()),
        ) {
            errors.push(e.to_string());
        }

        // Check members for duplicates
        if let Err(e) = check_duplicates(
            team.name(),
            "members",
            team.explicit_members().iter().map(|m| m.github.as_str()),
        ) {
            errors.push(e.to_string());
        }

        let alumni = || {
            team.explicit_alumni()
                .iter()
                .map(|alum| alum.github.as_str())
        };

        // Check alumni for duplicates
        if let Err(e) = check_duplicates(team.name(), "alumni", alumni()) {
            errors.push(e.to_string());
        }

        // Check leads + alumni for duplicates
        if let Err(e) = check_duplicates(
            team.name(),
            "leads + alumni",
            alumni().chain(team.explicit_leads().iter().map(|s| s.as_str())),
        ) {
            errors.push(e.to_string());
        }

        // Check members + alumni for duplicates
        if let Err(e) = check_duplicates(
            team.name(),
            "members + alumni",
            alumni().chain(team.explicit_members().iter().map(|s| s.github.as_str())),
        ) {
            errors.push(e.to_string());
        }

        Ok(())
    });
}

/// Alumni team must consist only of automatically populated alumni from the other teams
fn validate_alumni(data: &Data, errors: &mut Vec<String>) {
    let Some(alumni_team) = data.team("alumni") else {
        errors.push("cannot find an 'alumni' team".to_owned());
        return;
    };
    if !alumni_team.explicit_members().is_empty() {
        errors.push("'alumni' team must not have explicit members; move them to the appropriate team's alumni entry".to_owned());
    }

    // Teams must contain an `alumni = […]` field (even if empty) so that there
    // is an obvious place to move contributors within the same file when
    // removing from `members`.
    //
    // Marker teams are exempt from this, as well as teams which comprise only
    // members of other teams via `include-team-leads` or similar; they do not
    // need `alumni = […]`. For these teams, the correct place to put alumni is
    // in the same team they're being included from.
    wrapper(data.teams(), errors, |team, _| {
        // Exhaustive destructuring to ensure this code is touched if a new
        // "include" settings is introduced.
        let TeamPeople {
            leads: _,
            members,
            alumni,
            included_teams,
            include_team_leads,
            include_wg_leads,
            include_project_group_leads,
            include_all_team_members,
            include_all_alumni,
        } = team.raw_people();

        if alumni.is_none() {
            let exempt_team_kind = match team.kind() {
                TeamKind::MarkerTeam => true,
                TeamKind::Team | TeamKind::WorkingGroup | TeamKind::ProjectGroup => false,
            };
            let exempt_composition = members.is_empty() // intentionally not team.members(data).is_empty()
                && (*include_team_leads
                    || *include_wg_leads
                    || *include_project_group_leads
                    || *include_all_team_members
                    || *include_all_alumni
                    || !included_teams.is_empty());
            let exempt = exempt_team_kind || exempt_composition;
            if !exempt {
                let team_name = team.name();
                bail!("team '{team_name}' needs an `alumni = []` entry");
            }
        }
        Ok(())
    });
}

fn validate_active_teams(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        // case 1: team has active members, which is okay
        if !team.members(data)?.is_empty() {
            return Ok(());
        }

        // case 2: team has subteams, which is okay
        if data.subteams_of(team.name()).next().is_some() {
            return Ok(());
        }

        // case 3: team is a marker just for email redirects
        if team.kind() == TeamKind::MarkerTeam
            && !team.raw_lists().is_empty()
            && team.raw_lists().iter().all(TeamList::is_nonteam_redirect)
        {
            return Ok(());
        }

        bail!(
            "team '{}' does not satisfy activity requirements and should be archived",
            team.name()
        );
    })
}

fn validate_archived_teams(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.archived_teams(), errors, |team, _| {
        if !team.members(data)?.is_empty() {
            bail!(
                "archived team '{}' must not have current members; please move members to that team's alumni",
                team.name()
            );
        }
        if !team.leads().is_empty() {
            bail!(
                "archived team '{}' must not have team leads; please move members to that team's alumni",
                team.name()
            );
        }
        Ok(())
    })
}

/// Ensure every person is part of at least one team (active or archived)
fn validate_inactive_members(data: &Data, errors: &mut Vec<String>) {
    let mut referenced_members = HashSet::new();
    wrapper(
        data.teams().chain(data.archived_teams()),
        errors,
        |team, _| {
            let members = team.members(data)?;
            for member in members {
                referenced_members.insert(member);
            }
            for person in team.explicit_alumni() {
                referenced_members.insert(person.github.as_str());
            }
            for list in team.raw_lists() {
                for person in &list.extra_people {
                    referenced_members.insert(person);
                }
            }
            Ok(())
        },
    );

    let all_members = data.people().map(|p| p.github()).collect::<HashSet<_>>();
    // All the individual contributors to any Rust controlled repos
    let all_ics = data
        .all_repos()
        .flat_map(|r| r.access.individuals.keys())
        .map(|n| n.as_str())
        .collect::<HashSet<_>>();
    let zulip_groups = match data.zulip_groups() {
        Ok(z) => z,
        Err(e) => {
            errors.push(format!("could not get all the Zulip groups: {e}"));
            return;
        }
    };
    // All people in that are included in a Zulip group which can contain people not in all_members
    let all_extra_zulip_people = zulip_groups
        .values()
        .flat_map(|z| z.members())
        .filter_map(|m| match m {
            ZulipMember::MemberWithId { github, .. } | ZulipMember::MemberWithoutId { github } => {
                Some(github.as_str())
            }
            ZulipMember::JustId(_) => None,
        })
        .collect::<HashSet<_>>();
    wrapper(
        all_members.difference(&referenced_members),
        errors,
        |person, _| {
            if !data.person(person).unwrap().permissions().has_any()
                && !all_ics.contains(person)
                && !all_extra_zulip_people.contains(person)
            {
                bail!(
                    "person `{person}` is not a member of any team (active or archived), \
                    has no permissions, is not an individual contributor to any repo, and \
                    is not included as a extra person in a Zulip group",
                );
            }
            Ok(())
        },
    );
}

/// Ensure every member of a team with a mailing list has an email address
fn validate_list_email_addresses(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        let lists = team.lists(data)?;
        if lists.is_empty() {
            return Ok(());
        }
        wrapper(team.members(data)?.iter(), errors, |member, _| {
            if let Some(member) = data.person(member)
                && let Email::Missing = member.email()
            {
                bail!(
                    "person `{}` is a member of at least one mailing list ({}) but has no email address",
                    member.github(),
                    lists
                        .iter()
                        .map(|l| l.address())
                        .collect::<Vec<_>>()
                        .join(", "),
                );
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure members of extra-people in a list are real people
fn validate_list_extra_people(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.raw_lists().iter(), errors, |list, _| {
            for person in &list.extra_people {
                if data.person(person).is_none() {
                    bail!(
                        "person `{}` does not exist (in list `{}`)",
                        person,
                        list.address
                    );
                }
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure members of extra-people in a list are real people
fn validate_list_extra_teams(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.raw_lists().iter(), errors, |list, _| {
            for list_team in &list.extra_teams {
                if data.team(list_team).is_none() {
                    bail!(
                        "team `{}` does not exist (in list `{}`)",
                        list_team,
                        list.address
                    );
                }
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure the list addresses are correct
fn validate_list_addresses(data: &Data, errors: &mut Vec<String>) {
    let email_re = Regex::new(r"^[a-zA-Z0-9_\.-]+@([a-zA-Z0-9_\.-]+)$").unwrap();
    let config = data.config().allowed_mailing_lists_domains();
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.raw_lists().iter(), errors, |list, _| {
            if let Some(captures) = email_re.captures(&list.address) {
                if !config.contains(&captures[1]) {
                    bail!("list address on a domain we don't own: `{}`", list.address);
                }
            } else {
                bail!("invalid list address: `{}`", list.address);
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure people email addresses are correct
fn validate_people_addresses(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.people(), errors, |person, _| {
        if let Email::Present(email) = person.email()
            && !email.contains('@')
        {
            bail!("invalid email address of `{}`: {}", person.github(), email);
        }
        Ok(())
    });
}

/// Ensure personal email provided for people with access to Google Workspace
fn validate_people_gws(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.people(), errors, |person, _| {
        if person.google_workspace().is_some() {
            return match person.email() {
                Email::Missing | Email::Disabled => {
                    bail!("google workspace requires a personal user email")
                }
                Email::Present(_) => Ok(()),
            };
        }

        Ok(())
    });
}

/// Ensure hardware keys declared for a person actually exist as assets
/// and are not dangling or duplicated per person
fn validate_people_hardware_keys_ownership(data: &Data, errors: &mut Vec<String>) {
    let all_declared_keys = data
        .people()
        .flat_map(|p| p.hardware_keys().map(|k| (p.name(), k)))
        .fold(BTreeSet::new(), |mut declared, (person, key)| {
            if !declared.insert(key.clone()) {
                errors.push(format!(
                    "the following hardware-key `{}` is declared for `{}` and another team member",
                    key, person
                ));
            }

            if !data.are_hardware_key_files_present(key) {
                errors.push(format!(
                    "hardware key `{}` is declared for person `{}` but assets could not be found",
                    key, person,
                ))
            }

            declared
        });

    let dangling_keys = data
        .hardware_keys()
        .difference(&all_declared_keys)
        .map(String::as_str)
        .collect::<Vec<_>>();

    if !dangling_keys.is_empty() {
        errors.push(format!(
            "the following hardware-key files exist but do not belong to any person: {}",
            dangling_keys.join(","),
        ));
    }
}

/// Ensure members of teams with permissions don't explicitly have those permissions
fn validate_duplicate_permissions(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.members(data)?.iter(), errors, |member, _| {
            if let Some(person) = data.person(member) {
                for permission in &Permissions::available(data.config()) {
                    if team.permissions().has(permission)
                        && person.permissions().has_directly(permission)
                    {
                        bail!(
                            "user `{}` has the permission `{}` both explicitly and through \
                             the `{}` team",
                            member,
                            permission,
                            team.name()
                        );
                    }
                }
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure the permissions are valid
fn validate_permissions(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        team.permissions()
            .validate(format!("team `{}`", team.name()), data.config())?;
        team.leads_permissions()
            .validate(format!("team `{}`", team.name()), data.config())?;
        Ok(())
    });
    wrapper(data.people(), errors, |person, _| {
        person
            .permissions()
            .validate(format!("user `{}`", person.github()), data.config())?;
        Ok(())
    });
}

/// Ensure there are no duplicate rfcbot labels
fn validate_rfcbot_labels(data: &Data, errors: &mut Vec<String>) {
    let mut labels = HashSet::new();
    wrapper(data.teams(), errors, move |team, errors| {
        if let Some(rfcbot) = team.rfcbot_data()
            && !labels.insert(rfcbot.label.clone())
        {
            errors.push(format!("duplicate rfcbot label: {}", rfcbot.label));
        }
        Ok(())
    });
}

/// Ensure rfcbot's exclude-members only contains not duplicated team members
fn validate_rfcbot_exclude_members(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, move |team, errors| {
        if let Some(rfcbot) = team.rfcbot_data() {
            let mut exclude = HashSet::new();
            let members = team.members(data)?;
            wrapper(rfcbot.exclude_members.iter(), errors, move |member, _| {
                if !exclude.insert(member) {
                    bail!(
                        "duplicate member in `{}` rfcbot.exclude-members: {}",
                        team.name(),
                        member
                    );
                }
                if !members.contains(member.as_str()) {
                    bail!(
                        "person `{}` is not a member of team `{}` (in rfcbot.exclude-members)",
                        member,
                        team.name()
                    );
                }
                Ok(())
            });
        }
        Ok(())
    });
}

/// Ensure team names are alphanumeric + `-`
fn validate_team_names(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        if !ascii_kebab_case(team.name()) {
            bail!(
                "team name `{}` can only be alphanumeric with hyphens",
                team.name()
            );
        }
        Ok(())
    });
}

/// Ensure GitHub teams are unique and in the allowed orgs
fn validate_github_teams(data: &Data, errors: &mut Vec<String>) {
    let mut found = HashMap::new();
    let allowed = data.config().allowed_github_orgs();
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(
            team.github_teams(data)?.into_iter(),
            errors,
            |gh_team, _| {
                if !allowed.contains(gh_team.org) {
                    bail!(
                        "GitHub organization `{}` isn't allowed (in team `{}`)",
                        gh_team.org,
                        team.name()
                    );
                }
                if let Some(other) = found.insert((gh_team.org, gh_team.name), team.name()) {
                    bail!(
                        "GitHub team `{}/{}` is defined for both the `{}` and `{}` teams",
                        gh_team.org,
                        gh_team.name,
                        team.name(),
                        other
                    );
                }
                Ok(())
            },
        );
        Ok(())
    });
}

/// Ensure there are no misspelled GitHub account names
async fn validate_github_usernames(data: &Data, github: &GitHubApi, errors: &mut Vec<String>) {
    let active_members = match data.active_members() {
        Ok(m) => m,
        Err(err) => {
            errors.push(format!("couldn't get active members: {err}"));
            return;
        }
    };

    let people = data
        .people()
        .filter(|p| active_members.contains(p.github()))
        .map(|p| (p.github_id(), p))
        .collect::<HashMap<_, _>>();

    match github
        .usernames(&people.keys().cloned().collect::<Vec<_>>())
        .await
    {
        Ok(res) => wrapper(res.iter(), errors, |(id, name), _| {
            let original = people[id].github();
            if original != name {
                bail!("GitHub user `{}` changed username to `{}`", original, name);
            }
            Ok(())
        }),
        Err(err) => errors.push(format!("couldn't verify GitHub usernames: {err}")),
    }
}

/// Ensure the user doens't put an URL as the Zulip stream name.
fn validate_zulip_stream_name(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        if let Some(stream) = team.website_data().and_then(|ws| ws.zulip_stream())
            && stream.starts_with("https://")
        {
            bail!(
                "the zulip stream name of the team `{}` is a link: only the name is required",
                team.name()
            );
        }
        Ok(())
    })
}

/// Ensure teams have a parent team.
fn validate_subteam_of_required(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        let top_level = team.top_level().unwrap_or(false);
        if top_level && team.subteam_of().is_some() {
            bail!(
                "team `{}` specifies both top-level=true and subteam-of, \
                it should only specify one or the other",
                team.name()
            );
        }
        if top_level && team.kind() != TeamKind::Team {
            bail!(
                "team `{}` is top-level, but is a `{}` team kind, \
                 it must be a normal team (don't specify \"kind\")",
                team.name(),
                team.kind()
            );
        }
        if team.kind() != TeamKind::MarkerTeam
            && team.subteam_of().is_none()
            && !matches!(team.name(), "leadership-council" | "core")
            && !top_level
        {
            bail!(
                "team `{}` must specify `subteam-of` or top-level=true",
                team.name()
            );
        }
        Ok(())
    })
}

/// Ensure every member of a team that has a Zulip group has a Zulip id
async fn validate_zulip_users(data: &Data, zulip: &ZulipApi, errors: &mut Vec<String>) {
    let by_id = match zulip.get_users(false).await {
        Ok(u) => u.iter().map(|u| u.user_id).collect::<HashSet<_>>(),
        Err(err) => {
            errors.push(format!("couldn't verify Zulip users: {err}"));
            return;
        }
    };
    let zulip_groups = match data.zulip_groups() {
        Ok(zgs) => zgs,
        Err(err) => {
            errors.push(format!("couldn't get all the Zulip groups: {err}"));
            return;
        }
    };
    wrapper(zulip_groups.iter(), errors, |(group_name, group), _| {
        let missing_members = group
            .members()
            .iter()
            .filter_map(|m| match m {
                ZulipMember::MemberWithId { github, zulip_id } if !by_id.contains(zulip_id) => {
                    Some(github.clone())
                }
                ZulipMember::JustId(zulip_id) if !by_id.contains(zulip_id) => {
                    Some(format!("ID: {zulip_id}"))
                }
                ZulipMember::MemberWithoutId { github } => Some(github.clone()),
                _ => None,
            })
            .collect::<HashSet<_>>();
        if !missing_members.is_empty() {
            bail!(
                "the \"{}\" Zulip group includes members who don't appear on Zulip: {}",
                group_name,
                missing_members.into_iter().collect::<Vec<_>>().join(", ")
            );
        }
        Ok(())
    })
}

/// Ensure that no two users have the same Zulip ID
fn validate_unique_zulip_user_ids(data: &Data, errors: &mut Vec<String>) {
    let mut zulip_ids = HashMap::new();
    wrapper(data.people(), errors, |person, _| {
        if let Some(zulip_id) = person.zulip_id()
            && let Some(previous) = zulip_ids.insert(zulip_id, person.github())
        {
            return Err(anyhow::anyhow!(
                "{previous} and {} have the same Zulip user ID: {zulip_id}",
                person.github()
            ));
        }
        Ok(())
    })
}

/// Ensure that every active member except a few remaining people on an allowlist have a Zulip ID.
fn validate_present_zulip_id(data: &Data, errors: &mut Vec<String>) {
    wrapper(
        data.active_members().unwrap().iter(),
        errors,
        |person, _| {
            let Some(person) = data.person(person) else {
                return Err(anyhow::anyhow!("Person {person} not found"));
            };
            if person.zulip_id().is_none()
                && !data
                    .config()
                    .members_without_zulip_id()
                    .contains(person.github())
            {
                return Err(anyhow::anyhow!(
                    "User {} does not have a Zulip ID",
                    person.github()
                ));
            }
            Ok(())
        },
    )
}

/// Ensure people in the missing Zulip ID allowlist do not actually have Zulip ID configured.
fn validate_zulip_id_allowlist(data: &Data, errors: &mut Vec<String>) {
    // Sort for deterministic output
    let mut members = data
        .config()
        .members_without_zulip_id()
        .iter()
        .collect::<Vec<_>>();
    members.sort();
    for member in members {
        let Some(person) = data.person(member) else {
            errors.push(format!(
                "Person {member} in Zulip ID allowlist does not exist"
            ));
            continue;
        };
        if person.zulip_id().is_some() {
            errors.push(format!(
                "Person {member} in Zulip ID allowlist has Zulip ID configured. Please remove them from the `members-without-zulip-id` list in `config.toml`"
            ));
        }
    }
}

/// Ensure team members in Zulip groups have a Zulip id
fn validate_zulip_group_ids(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        let groups = team.zulip_groups(data)?;
        // Returns if group is empty or all the groups don't include the team members
        if groups.is_empty() || groups.iter().all(|g| !g.includes_team_members()) {
            return Ok(());
        }

        for group in groups {
            wrapper(group.members().iter(), errors, |member, _| {
                match member {
                    ZulipMember::MemberWithId { .. } | ZulipMember::JustId(_) => {
                        // Okay, have zulip IDs.
                    }
                    ZulipMember::MemberWithoutId { github } => {
                        if !data.config().members_without_zulip_id().contains(github) {
                            // Bad, only github handle, no zulip ID, even though included in zulip user
                            // group
                            bail!(
                                "person `{}` in '{}' is a member of a Zulip user group '{}' but has no \
                                Zulip id",
                                github,
                                team.name(),
                                group.name()
                            );
                        }
                    }
                }
                Ok(())
            });
        }

        Ok(())
    });
}

/// Ensure team members in Zulip streams have a Zulip id
fn validate_zulip_stream_ids(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        let streams = team.zulip_streams(data)?;
        // Returns if stream is empty or all the streams don't include the team members
        if streams.is_empty() || streams.iter().all(|s| !s.includes_team_members()) {
            return Ok(());
        }

        wrapper(streams.iter(), errors, |stream, errors| {
            wrapper(stream.members().iter(), errors, |member, _| {
                match member {
                    ZulipMember::MemberWithId { .. } | ZulipMember::JustId(_) => {}
                    ZulipMember::MemberWithoutId { github } => {
                        if !data.config().members_without_zulip_id().contains(github) {
                            bail!(
                                "person `{github}` is a member of a Zulip stream `{}` defined in team `{}`, but has no Zulip id",
                                stream.name(),
                                team.name()
                            );
                        }
                    }
                }
                Ok(())
            });
            Ok(())
        });
        Ok(())
    });
}

/// Ensure there is at most one definition for any given Zulip group
fn validate_unique_zulip_groups(data: &Data, errors: &mut Vec<String>) {
    let mut groups = HashMap::new();
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(
            team.zulip_groups(data).iter().flatten(),
            errors,
            |group, _| {
                if let Some(other_team) = groups.insert(group.name().to_owned(), team.name()) {
                    bail!(
                        "the Zulip group `{}` is defined in both `{}` and `{}` team definitions",
                        group.name(),
                        team.name(),
                        other_team
                    );
                }
                Ok(())
            },
        );
        Ok(())
    });
}

/// Ensure there is at most one definition for any given Zulip group
fn validate_unique_zulip_streams(data: &Data, errors: &mut Vec<String>) {
    let mut streams = HashMap::new();
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(
            team.zulip_streams(data).iter().flatten(),
            errors,
            |stream, _| {
                if let Some(other_team) = streams.insert(stream.name().to_owned(), team.name()) {
                    bail!(
                        "the Zulip stream `{}` is defined in both `{}` and `{}` team definitions",
                        stream.name(),
                        team.name(),
                        other_team
                    );
                }
                Ok(())
            },
        );
        Ok(())
    });
}

/// Ensure members of extra-people in a Zulip user group are real people
fn validate_zulip_group_extra_people(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.raw_zulip_groups().iter(), errors, |group, _| {
            for person in &group.common.extra_people {
                if data.person(person).is_none() {
                    bail!(
                        "person `{}` does not exist (in Zulip group `{}`)",
                        person,
                        group.common.name
                    );
                }
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure members of extra-people in a Zulip user group are real people
fn validate_zulip_stream_extra_people(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, errors| {
        wrapper(team.raw_zulip_streams().iter(), errors, |stream, _| {
            for person in &stream.common.extra_people {
                if data.person(person).is_none() {
                    bail!(
                        "person `{}` does not exist (in Zulip stream `{}`)",
                        person,
                        stream.common.name
                    );
                }
            }
            Ok(())
        });
        Ok(())
    });
}

/// Ensure repos reference valid teams and that they are unique
fn validate_repos(data: &Data, errors: &mut Vec<String>) {
    let allowed_orgs = data.config().allowed_github_orgs();
    let mut repo_map = HashSet::new();

    wrapper(data.all_repos(), errors, |repo, _| {
        if !repo_map.insert(format!("{}/{}", repo.org, repo.name)) {
            bail!("The repo {}/{} is duplicated", repo.org, repo.name);
        }

        if !allowed_orgs.contains(&repo.org) {
            bail!(
                "The repo '{}' is in an invalid org '{}'",
                repo.name,
                repo.org
            );
        }
        for team_name in repo.access.teams.keys() {
            check_team_access(data, repo, team_name).with_context(|| {
                format!("Access for the repo {}/{} is invalid", repo.org, repo.name)
            })?;
        }

        for name in repo.access.individuals.keys() {
            if data.person(name).is_none() {
                bail!(
                    "Access for the repo {}/{} is invalid: '{}' is not the name of a person in the team repo",
                    repo.org,
                    repo.name,
                    name
                );
            }
        }
        Ok(())
    });
}

fn check_team_access(data: &Data, repo: &Repo, team_name: &str) -> anyhow::Result<()> {
    let team = data
        .team(team_name)
        .with_context(|| format!("The file 'teams/{team_name}.toml' does not exist."))?;
    if data.is_team_archived(team.name(), &repo.org) {
        bail!(
            "The team '{}/{team_name}' is archived. Please remove the team access from the `[access.teams]` section of the repo",
            repo.org
        );
    }

    let are_gh_teams_in_org = team.github_teams(data)?.iter().any(|t| t.org == repo.org);
    anyhow::ensure!(
        are_gh_teams_in_org,
        "The team '{team_name}' does not have any GitHub teams in the org '{}'.",
        repo.org
    );
    Ok(())
}

fn validate_archived_repos(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.archived_repos(), errors, |repo, _| {
        if !repo.access.teams.is_empty() {
            bail!("archived repo '{}' should not have any teams", repo.name);
        }
        Ok(())
    });
}

/// Validate that environments have valid names (non-empty) and deployment patterns
fn validate_environments(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.all_repos(), errors, |repo, _| {
        for (env_name, env) in &repo.environments {
            if env_name.is_empty() {
                bail!(
                    "repo {}/{} has an environment with an empty name",
                    repo.org,
                    repo.name
                );
            }
            // Environment names should not contain special characters that could cause issues
            // with GitHub API URLs or shell commands. Forward and backward slashes are particularly
            // problematic as they can be interpreted as path separators
            //in URLs (/repos/{owner}/{repo}/environments/{name}) and file systems,
            //potentially leading to security vulnerabilities or API routing issues.
            if env_name.contains('/') || env_name.contains('\\') {
                bail!(
                    "repo {}/{} has an environment '{}' with invalid characters (/, \\)",
                    repo.org,
                    repo.name,
                    env_name
                );
            }

            // Validate branch and tag patterns are not empty and not duplicated
            let mut seen_branches = HashSet::new();
            let mut seen_tags = HashSet::new();

            // Validate branch patterns (new field)
            for branch in &env.branches {
                if branch.is_empty() {
                    bail!(
                        "repo {}/{} environment '{}' has an empty branch pattern",
                        repo.org,
                        repo.name,
                        env_name
                    );
                }
                if !seen_branches.insert(branch) {
                    bail!(
                        "repo {}/{} environment '{}' has duplicate branch pattern '{}'",
                        repo.org,
                        repo.name,
                        env_name,
                        branch
                    );
                }
            }

            // Validate tag patterns (new field)
            for tag in &env.tags {
                if tag.is_empty() {
                    bail!(
                        "repo {}/{} environment '{}' has an empty tag pattern",
                        repo.org,
                        repo.name,
                        env_name
                    );
                }
                if !seen_tags.insert(tag) {
                    bail!(
                        "repo {}/{} environment '{}' has duplicate tag pattern '{}'",
                        repo.org,
                        repo.name,
                        env_name,
                        tag
                    );
                }
            }
        }

        // No need to check for duplicate environment names since HashMap keys are unique
        Ok(())
    });
}

fn validate_pages(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.all_repos(), errors, |repo, _| {
        let pages = repo.normalized_pages()?;
        if matches!(pages, Some(Pages::Workflow)) && !repo.environments.contains_key("github-pages")
        {
            bail!(
                "repo {}/{} configures workflow GitHub Pages without a `github-pages` environment; add `[environments.github-pages]`",
                repo.org,
                repo.name
            );
        }
        Ok(())
    });
}

/// Validate that rulesets make sense in combination with used bots.
fn validate_rulesets(data: &Data, errors: &mut Vec<String>) {
    let github_teams = data.github_teams();

    wrapper(data.repos(), errors, |repo, _| {
        let bors_configured = repo.bots.iter().any(|b| matches!(b, Bot::Bors));
        let mut pattern_counts = HashMap::new();

        for ruleset in &repo.rulesets {
            *pattern_counts
                .entry((ruleset.target, ruleset.pattern.as_str()))
                .or_insert(0usize) += 1;
        }

        for ruleset in &repo.rulesets {
            let key = (ruleset.target, ruleset.pattern.as_str());
            let occurrences = pattern_counts
                .get(&key)
                .with_context(|| format!("pattern_counts should contain the key {key:?}"))?;
            if *occurrences > 1 && ruleset.name.is_none() {
                bail!(
                    r#"repo '{}' uses multiple {:?} rulesets with the pattern `{}`; when multiple rulesets share the same target and pattern, each ruleset must specify `name`"#,
                    repo.name,
                    ruleset.target,
                    ruleset.pattern,
                );
            }

            for team in &ruleset.allowed_merge_teams {
                let key = (repo.org.clone(), team.clone());
                if !github_teams.contains(&key) {
                    bail!(
                        r#"repo '{}' uses a ruleset for {} that mentions the '{}' github team; but that team does not seem to exist"#,
                        repo.name,
                        ruleset.pattern,
                        team
                    );
                }
                if !repo.access.teams.contains_key(team) {
                    bail!(
                        r#"repo '{}' uses a ruleset for {} that has an allowed merge team '{}', but that team is not mentioned in [access.teams]"#,
                        repo.name,
                        ruleset.pattern,
                        team
                    );
                }
            }

            if !ruleset.pr_required {
                // It does not make sense to use CI checks when a PR is not required, because with a
                // CI check, it would not be possible to push into the branch without a PR anyway.
                if !ruleset.ci_checks.is_empty() {
                    bail!(
                        r#"repo '{}' uses a ruleset for {} that does not require a PR, but has non-empty `ci-checks`"#,
                        repo.name,
                        ruleset.pattern,
                    );
                }
                if let Some(required_approvals) = ruleset.required_approvals
                    && required_approvals > 0
                {
                    bail!(
                        r#"repo '{}' uses a ruleset for {} that does not require a PR, but `required-approvals` is greater than 0"#,
                        repo.name,
                        ruleset.pattern,
                    );
                }
                if ruleset.require_code_owner_review {
                    bail!(
                        r#"repo '{}' uses a ruleset for {} that does not require a PR, but enables `require-code-owner-review`"#,
                        repo.name,
                        ruleset.pattern,
                    );
                }
            }

            if ruleset.require_up_to_date_branches && ruleset.ci_checks.is_empty() {
                bail!(
                    r#"repo '{}' uses a ruleset for {} that enables `require-up-to-date-branches`, but has empty `ci-checks`"#,
                    repo.name,
                    ruleset.pattern,
                );
            }

            if ruleset.merge_queue.enabled && ruleset.pattern.contains('*') {
                bail!(
                    r#"repo '{}' uses a ruleset for {} that enables `merge-queue`, but GitHub merge queues only support exact ref names patterns"#,
                    repo.name,
                    ruleset.pattern,
                );
            }

            if ruleset.require_linear_history
                && ruleset.merge_queue.enabled
                && ruleset.merge_queue.method == MergeQueueMethod::Merge
            {
                bail!(
                    r"repo '{}' uses a ruleset for {} that requires linear commit history, but also requires a merge queue using the default merging method `merge`, which is not compatible",
                    repo.name,
                    ruleset.pattern,
                );
            }

            let managed_by_bors = ruleset.bypass_apps.contains(&BypassApp::Bors);
            if managed_by_bors {
                if !bors_configured {
                    bail!(
                        r#"repo '{}' uses bors to manage a ruleset for '{}', but bors is not enabled. Add "bors" to the `bots` array"#,
                        repo.name,
                        ruleset.pattern,
                    );
                }
                if ruleset.required_approvals.is_some()
                    || ruleset.dismiss_stale_review
                    || ruleset.require_code_owner_review
                    || !ruleset.pr_required
                    || !ruleset.allowed_merge_teams.is_empty() && !ruleset.pattern.contains('*')
                {
                    bail!(
                        r#"repo '{}' uses bors, but its ruleset for {} uses invalid
attributes (`required-approvals`, `dismiss-stale-review`, `require-code-owner-review`, `pr-required` or `allowed-merge-teams`).
Please remove the attributes when using bors"#,
                        repo.name,
                        ruleset.pattern,
                    );
                }
            }
        }
        Ok(())
    })
}

/// Validate crates.io crate configuration.
fn validate_trusted_publishing(data: &Data, errors: &mut Vec<String>) {
    let mut crates = HashMap::new();
    wrapper(data.all_repos(), errors, |repo, _| {
        let repo_name = format!("{}/{}", repo.org, repo.name);
        for publishing in &repo.crates_io {
            if publishing.crates.is_empty() {
                return Err(anyhow::anyhow!(
                    "Repository `{repo_name}` has a [[crates-io]] section with an empty set of crates.",
                ));
            }

            if publishing.environment.is_some() != publishing.workflow_filename.is_some() {
                return Err(anyhow::anyhow!(
                    "Repository `{repo_name}` configures trusted publishing. In that case, it must provide both the `publish-workflow` and `environment`.",
                ));
            }

            // Validate that the environment referenced in crates-io exists
            if let Some(environment) = &publishing.environment
                && !repo.environments.contains_key(environment)
            {
                return Err(anyhow::anyhow!(
                    "Repository `{repo_name}` configures trusted publishing with environment `{environment}` which is not defined in the repository's environments. Please add an environment with this name in the repository configuration.",
                ));
            }

            for krate in &publishing.crates {
                if let Some(prev_repo) = crates.insert(krate.clone(), repo_name.clone()) {
                    return Err(anyhow::anyhow!(
                        "Repository `{repo_name}` configures trusted publishing for crate `{krate}` that is also configured in `{prev_repo}`. Each crate can only be configured once.",
                    ));
                }
            }

            if publishing.environment.is_some() && publishing.teams.is_empty() {
                return Err(anyhow::anyhow!(
                    "Repository `{repo_name}` has no owner teams for crates `{}`, but it configures trusted publishing. Each publishable crate must be owned at least by a single team.",
                    publishing.crates.join(", ")
                ));
            }

            for team in &publishing.teams {
                let Some(team) = data.team(team) else {
                    return Err(anyhow::anyhow!(
                        "Repository `{repo_name}` configures crates.io access for team `{team}`, which does not exist.",
                    ));
                };
                let has_some_gh_team = team
                    .github_teams(data)?
                    .into_iter()
                    .any(|team| team.org == repo.org);
                if !has_some_gh_team {
                    return Err(anyhow::anyhow!(
                        "Repository `{repo_name}` configures crates.io access for team `{}`, but it has no GitHub teams in organization `{}`.",
                        team.name(),
                        repo.org
                    ));
                }
            }
        }
        Ok(())
    })
}

/// Enforce that roles are only assigned to a valid team member, and that the
/// same role id always has a consistent description across teams (because the
/// role id becomes the Fluent id used for translation).
fn validate_member_roles(data: &Data, errors: &mut Vec<String>) {
    let mut role_descriptions = HashMap::new();

    wrapper(
        data.teams().chain(data.archived_teams()),
        errors,
        |team, errors| {
            let team_name = team.name();
            let mut role_ids = HashSet::new();

            for role in team.roles() {
                let role_id = &role.id;
                if !ascii_kebab_case(role_id) {
                    errors.push(format!(
                        "role id {role_id:?} must be alphanumeric with hyphens",
                    ));
                }

                match role_descriptions.entry(&role.id) {
                    Entry::Vacant(entry) => {
                        entry.insert(&role.description);
                    }
                    Entry::Occupied(entry) => {
                        if **entry.get() != role.description {
                            errors.push(format!(
                                "role '{role_id}' has inconsistent description between \
                                different teams; if this is intentional, you must give \
                                those roles different ids",
                            ));
                        }
                    }
                }

                if !role_ids.insert(&role.id) {
                    errors.push(format!(
                        "role '{role_id}' is duplicated in team '{team_name}'",
                    ));
                }
            }

            for member in team.explicit_members() {
                for role in &member.roles {
                    if !role_ids.contains(role) {
                        errors.push(format!(
                            "person '{person}' in team '{team_name}' has unrecognized role '{role}'",
                            person = member.github,
                        ));
                    }
                }
            }

            Ok(())
        },
    );
}

/// Validate that admin access is not used anywhere
fn validate_admin_access(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.all_repos(), errors, |repo, errors| {
        wrapper(repo.access.teams.iter(), errors, |(team, permission), _| {
            if let RepoPermission::Admin = permission {
                bail!(
                    "Repository {}/{} uses `admin` permission for team `{team}`",
                    repo.org,
                    repo.name
                );
            } else {
                Ok(())
            }
        });
        wrapper(
            repo.access.individuals.iter(),
            errors,
            |(member, permission), _| {
                if let RepoPermission::Admin = permission {
                    bail!(
                        "Repository {}/{} uses `admin` permission for member `{member}`",
                        repo.org,
                        repo.name
                    );
                } else {
                    Ok(())
                }
            },
        );

        Ok(())
    });
}

/// We use Fluent ids which are lowercase alphanumeric with hyphens.
fn ascii_kebab_case(s: &str) -> bool {
    s.chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn wrapper<T, I, F>(iter: I, errors: &mut Vec<String>, mut func: F)
where
    I: Iterator<Item = T>,
    F: FnMut(T, &mut Vec<String>) -> Result<(), Error>,
{
    for item in iter {
        if let Err(err) = func(item, errors) {
            errors.push(format!("{err:?}"));
        }
    }
}

fn validate_website(data: &Data, errors: &mut Vec<String>) {
    wrapper(data.teams(), errors, |team, _| {
        match team.kind() {
            TeamKind::MarkerTeam => return Ok(()),
            TeamKind::Team | TeamKind::WorkingGroup | TeamKind::ProjectGroup => {}
        };
        if team.website_data().is_none() {
            bail!("team `{}` should have a `[website]` table", team.name());
        }
        Ok(())
    })
}
