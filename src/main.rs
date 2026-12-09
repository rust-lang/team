#![allow(clippy::enum_variant_names)]

mod data;
#[macro_use]
mod permissions;
mod api;
mod ci;
mod find_inactive_members;
mod schema;
mod static_api;
mod sync;
mod toml_manipulation;
mod validate;

const AVAILABLE_SERVICES: &[&str] = &[
    "github",
    "google-workspace",
    "mailgun",
    "zulip",
    "crates-io",
];

const USER_AGENT: &str = "https://github.com/rust-lang/team (infra@rust-lang.org)";

use api::zulip::ZulipApi;
use data::Data;
use schema::{Email, Team, TeamKind};

use crate::ci::{check_codeowners, generate_codeowners_file};
use crate::find_inactive_members::{InactiveTeamFilter, find_inactive_members};
use crate::schema::RepoPermission;
use crate::sync::run_sync_team;
use crate::sync::team_api::TeamApi;
use crate::toml_manipulation::{archive_repo, archive_team, move_person_to_alumni};
use anyhow::{Context, Error, bail, format_err};
use api::github;
use clap::Parser;
use jiff::{SignedDuration, Timestamp};
use log::{error, info, warn};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::process::Command;
use std::str::FromStr;

#[derive(clap::ValueEnum, Clone, Debug)]
enum DumpIndividualAccessGroupBy {
    Person,
    Repo,
}

#[derive(clap::ValueEnum, Clone, Debug)]
enum CreateAlumniPr {
    /// Create the alumni pull request on your behalf.
    Myself,
    /// Create the alumni pull request of behalf of someone else, who you are moving to alumni
    /// status.
    External,
}

#[derive(clap::Parser, Debug)]
/// Manage the Rust team members
struct Cli {
    /// Directory from which to load teams, repos and people.
    #[arg(long, global(true), default_value = ".")]
    data_dir: PathBuf,

    #[command(subcommand)]
    opts: RootOpts,
}

#[derive(clap::Parser, Clone, Debug)]
/// Manage the Rust team members
enum RootOpts {
    /// Check if the configuration is correct
    Check {
        /// Fail if optional checks are not executed
        #[arg(long)]
        strict: bool,
        /// Skip one or more validation steps
        #[arg(long, num_args = 1..)]
        skip: Vec<String>,
    },
    /// Add a new person from their GitHub profile
    AddPerson {
        github_name: String,
        /// Try to fetch the Zulip ID of the user, based on their GitHub handle or e-mail.
        #[arg(long)]
        fetch_zulip_id: bool,
    },
    /// Generate the static API
    StaticApi { dest: String },
    /// Print information about a person
    ShowPerson { github_username: String },
    /// List all teams
    DumpTeams {
        /// Whether to exclude listing working groups or not
        #[arg(long = "exclude-wgs")]
        exclude_working_groups: bool,
        /// Whether to exclude listing subteams or not
        #[arg(long)]
        exclude_subteams: bool,
        /// Whether to include listing project groups or not
        #[arg(long = "include-pgs")]
        include_project_groups: bool,
        /// Whether to list only leads of the team
        #[arg(long)]
        only_leads: bool,
    },
    /// Print the members of a team
    DumpTeam { name: String },
    /// Print all the emails in a list
    DumpList { name: String },
    /// Dump website internationalization data as a .ftl file
    DumpWebsite,
    /// Print all the people with a permission
    DumpPermission { name: String },
    /// Print all the people with an individual access to a repository
    DumpIndividualAccess {
        #[arg(long, default_value = "repo")]
        group_by: DumpIndividualAccessGroupBy,
    },
    /// Dump all repositories with their environments
    DumpEnvironments,
    /// Find inactive Project members
    FindInactiveMembers {
        /// Only look for teams whose name contains this string.
        #[arg(long)]
        team_filter: Option<String>,
        /// Include also working groups, project groups and marker teams in the search.
        #[arg(long)]
        include_all_teams: bool,
        /// Minimum number of days for which a user would have to not send any public
        /// Zulip message or not send any GitHub comment in `rust-lang` for them to be considered
        /// inactive.
        #[arg(long, default_value = "30")]
        cutoff_days: u64,
    },
    /// Move a person to alumni status
    MoveToAlumni {
        /// GitHub username of the person.
        username: String,
        /// Subset of teams in which the person should be moved to alumni.
        /// If not specified, then the person will be moved to alumni in all their teams.
        #[arg(long, value_delimiter = ',')]
        teams: Vec<String>,
        /// Create a git commit after moving the person to alumni and then
        /// create a pull request using the `gh` CLI tool.
        ///
        /// You will be redirected to the GitHub web interface to confirm the PR.
        ///
        /// Specify either `myself` or `external`, based on whether you are moving yourself to
        /// alumni, or if you are moving someone else to alumni.
        #[arg(long)]
        create_pr: Option<CreateAlumniPr>,
    },
    /// Encrypt an email address
    EncryptEmail,
    /// Decrypt an email address
    DecryptEmail,
    /// Generate a x25519 key for use with the email encryption module
    GenerateKey,
    /// Archive a repo or team, moving it to the archive directory
    #[clap(subcommand)]
    Archive(ArchiveOpts),
    /// CI scripts
    #[clap(subcommand)]
    Ci(CiOpts),
    /// Perform synchronization of the local data to live services.
    /// By default, a dry-run against the local team repository data
    /// is performed.
    ///
    /// Environment variables:
    /// - GITHUB_TOKEN          Authentication token with GitHub
    /// - MAILGUN_API_TOKEN     Authentication token with Mailgun
    /// - EMAIL_PRIVATE_KEY     Key used to decrypt encrypted emails in the team repo
    /// - ZULIP_USERNAME        Username of the Zulip bot
    /// - ZULIP_API_TOKEN       Authentication token of the Zulip bot
    #[clap(verbatim_doc_comment)]
    Sync(SyncOpts),
}

#[derive(clap::Parser, Clone, Debug)]
enum CiOpts {
    /// Generate the .github/CODEOWNERS file
    GenerateCodeowners,
    /// Check if the .github/CODEOWNERS file is up-to-date
    CheckCodeowners,
    /// Check for untracked repositories in GitHub organizations
    CheckUntrackedRepos {
        /// Create a TOML configuration file for each untracked repository.
        /// If at least one repository was missing and the file was created, exit with code 2.
        #[arg(long)]
        create_missing: bool,
    },
}

#[derive(clap::Parser, Clone, Debug)]
enum ArchiveOpts {
    /// Archive a repository
    Repo {
        /// Repository in "org/name" format (e.g. "rust-lang/homu")
        name: String,
    },
    /// Archive a team
    Team {
        /// Team name (e.g. "project-generic-associated-types")
        name: String,
    },
}

#[derive(clap::Parser, Clone, Debug)]
struct SyncOpts {
    /// Comma-separated list of available services
    #[clap(long, global(true), value_parser = clap::builder::PossibleValuesParser::new(
        AVAILABLE_SERVICES
    ), value_delimiter = ',')]
    services: Vec<String>,

    /// Source of the data against which is the sync performed.
    /// Possible values:
    /// - in-tree => use the current team checkout
    /// - production => use the live REST API team endpoint
    /// - <path> => use prebuilt directory at <path>
    #[arg(
        long("src"),
        global(true),
        default_value = "in-tree",
        verbatim_doc_comment
    )]
    source: DataSource,

    /// Command that should be performed.
    #[clap(subcommand)]
    command: Option<SyncCommand>,
}

#[derive(Clone, Debug)]
enum DataSource {
    /// Load data from the current `team` repo checkout.
    InTree,
    /// Load data from a prebuilt directory with JSON files.
    Prebuilt {
        /// Location of the directory.
        path: PathBuf,
    },
    /// Load data from the production `team` REST API.
    Production,
}

impl FromStr for DataSource {
    type Err = String;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        match input {
            "in-tree" => Ok(Self::InTree),
            "production" => Ok(Self::Production),
            path => {
                let path = PathBuf::from(path);
                if path.is_dir() {
                    Ok(Self::Prebuilt { path })
                } else {
                    Err(
                        "--src must be a path to an existing directory, `in-tree` or `production`"
                            .to_string(),
                    )
                }
            }
        }
    }
}

#[derive(clap::Parser, Clone, Debug)]
enum SyncCommand {
    /// Try to apply changes, but do not send any outgoing API requests.
    DryRun,
    /// Only print a diff of what would be changed.
    PrintPlan,
    /// Apply the changes to the specified services.
    Apply,
}

fn main() {
    let mut env = env_logger::Builder::new();
    env.format_timestamp(None);
    env.format_module_path(false);
    env.filter_module("rust_team", log::LevelFilter::Info);
    env.filter_module("sync_team", log::LevelFilter::Info);
    if std::env::var("RUST_TEAM_FORCE_COLORS").is_ok() {
        env.write_style(env_logger::WriteStyle::Always);
    }
    env.parse_default_env();
    env.init();

    let rt = tokio::runtime::Runtime::new().expect("Cannot create tokio runtime");
    if let Err(e) = rt.block_on(run()) {
        error!("{e:?}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Error> {
    let cli = Cli::parse();
    let data = Data::load(&cli.data_dir)?;
    match cli.opts {
        RootOpts::Check { strict, skip } => {
            crate::validate::validate(
                &data,
                strict,
                &skip.iter().map(|s| s.as_ref()).collect::<Vec<_>>(),
            )
            .await?;
        }
        RootOpts::AddPerson {
            ref github_name,
            fetch_zulip_id,
        } => {
            #[derive(serde::Serialize, Debug)]
            #[serde(rename_all = "kebab-case")]
            struct PersonToAdd<'a> {
                name: &'a str,
                github: &'a str,
                github_id: u64,
                #[serde(skip_serializing_if = "Option::is_none")]
                email: Option<&'a str>,
                #[serde(skip_serializing_if = "Option::is_none")]
                zulip_id: Option<u64>,
            }

            let github = github::GitHubApi::new();
            let user = github.user(github_name).await?;
            let github_name = user.login;
            let github_id = user.id;

            let mut zulip_id: Option<u64> = None;
            if fetch_zulip_id {
                let zulip = ZulipApi::new();
                let users = zulip.get_users(true).await.context("Cannot get user data from Zulip. Configure ZULIP_USER and ZULIP_TOKEN environment variables")?;

                // Try to find user by GitHub handle
                if let Some(zulip_user) = users.iter().find(|u| {
                    u.get_github_username().map(|login| login.to_lowercase())
                        == Some(github_name.to_lowercase())
                }) {
                    info!("Found Zulip ID {}", zulip_user.user_id);
                    zulip_id = Some(zulip_user.user_id);
                }
            }

            if data.person(&github_name).is_some() {
                bail!("person already in the repo: {}", github_name);
            }

            let file = cli
                .data_dir
                .join("people")
                .join(format!("{github_name}.toml"));
            std::fs::write(
                &file,
                toml::to_string_pretty(&PersonToAdd {
                    name: user.name.as_deref().unwrap_or_else(|| {
                        warn!(
                            "the person is missing the name on GitHub, defaulting to the username"
                        );
                        github_name.as_str()
                    }),
                    github: &github_name,
                    github_id,
                    email: user.email.as_deref().or_else(|| {
                        warn!("the person is missing the email on GitHub, leaving the field empty");
                        None
                    }),
                    zulip_id,
                })?
                .as_bytes(),
            )?;

            info!("written data to {}", file.display());
        }
        RootOpts::StaticApi { ref dest } => {
            let dest = PathBuf::from(dest);
            let generator = crate::static_api::Generator::new(&dest, &data)?;
            generator.generate()?;
        }
        RootOpts::ShowPerson {
            ref github_username,
        } => {
            let person = data
                .person(github_username)
                .ok_or_else(|| format_err!("unknown person"))?;

            println!("-- {} --", person.name());
            println!();

            println!("github: @{}", person.github());
            if let Some(zulip_id) = person.zulip_id() {
                let zulip = ZulipApi::new();
                match zulip.require_auth() {
                    Ok(()) => match zulip.get_user(zulip_id).await {
                        Ok(user) => println!("zulip: {} ({zulip_id})", user.name),
                        Err(err) => {
                            println!("zulip_id: {zulip_id}  # Failed to look up Zulip name: {err}")
                        }
                    },
                    Err(err) => {
                        // We have no authentication credentials, so don't even attempt the network access.
                        println!("zulip_id: {zulip_id}  # Skipped name lookup: {err}");
                    }
                }
            }
            if let Email::Present(email) = person.email() {
                println!("email: {email}");
            }
            println!();

            let mut bors_permissions = person.permissions().bors().clone();
            let mut other_permissions = person.permissions().booleans().clone();

            println!("teams:");
            let mut teams: Vec<_> = data
                .teams()
                .filter_map(|team| match team.contains_person(&data, person) {
                    Ok(true) => Some(Ok(team)),
                    Ok(false) => None,
                    Err(e) => Some(Err(e)),
                })
                .collect::<Result<_, _>>()?;
            teams.sort_by_key(|team| team.name());
            if teams.is_empty() {
                println!("  (none)");
            } else {
                for team in teams {
                    println!("  - {}", team.name());
                    bors_permissions.extend(team.permissions().bors().clone());
                    other_permissions.extend(team.permissions().booleans().clone());

                    if team.leads().contains(person.github()) {
                        bors_permissions.extend(team.leads_permissions().bors().clone());
                        other_permissions.extend(team.leads_permissions().booleans().clone());
                    }
                }
            }
            println!();

            let mut bors_permissions: Vec<_> = bors_permissions.into_iter().collect();
            bors_permissions.sort_by_key(|(repo, _)| repo.clone());
            println!("bors permissions:");
            if bors_permissions.is_empty() {
                println!("  (none)");
            } else {
                for (repo, perms) in bors_permissions {
                    println!("  - {repo}");
                    if perms.review() {
                        println!("    - review");
                    }
                    if perms.try_() {
                        println!("    - try");
                    }
                }
            }
            println!();

            let mut other_permissions: Vec<_> = other_permissions
                .into_iter()
                .filter_map(|(key, value)| if value { Some(key) } else { None })
                .collect();
            other_permissions.sort();
            println!("other permissions:");
            if other_permissions.is_empty() {
                println!("  (none)");
            } else {
                for key in other_permissions {
                    println!("  - {key}");
                }
            }
        }

        RootOpts::DumpTeams {
            exclude_working_groups,
            exclude_subteams,
            include_project_groups,
            only_leads,
        } => {
            for team in data.teams() {
                let excluded_wg = exclude_working_groups && team.kind() == TeamKind::WorkingGroup;
                let excluded_project_group =
                    !include_project_groups && team.kind() == TeamKind::ProjectGroup;
                let excluded_sub_teams = exclude_subteams && team.subteam_of().is_some();
                let excluded_marker_team = team.kind() == TeamKind::MarkerTeam;
                if excluded_wg
                    || excluded_project_group
                    || excluded_sub_teams
                    || excluded_marker_team
                {
                    continue;
                }
                println!("{} ({}):", team.name(), team.kind());
                if let Some(parent) = team.subteam_of() {
                    println!("  parent team: {parent}");
                }

                println!("  members: ");
                dump_team_members(team, &data, only_leads, 1)?;
            }
        }

        RootOpts::DumpTeam { ref name } => {
            let team = data.team(name).ok_or_else(|| format_err!("unknown team"))?;
            dump_team_members(team, &data, false, 0)?;
        }
        RootOpts::DumpList { ref name } => {
            let list = data
                .list(name)?
                .ok_or_else(|| format_err!("unknown list"))?;
            let mut emails = list.emails().iter().collect::<Vec<_>>();
            emails.sort();
            for email in emails {
                println!("{email}");
            }
        }
        RootOpts::DumpWebsite => {
            println!(
                "# Autogenerated by `cargo run dump-website` in https://github.com/rust-lang/team"
            );
            let mut teams: Vec<_> = data.teams().collect();
            teams.sort_by_key(|team| team.name());
            let mut roles = BTreeMap::new();
            for team in teams {
                if let Some(website) = team.website_data() {
                    let name = team.name();
                    println!("governance-team-{}-name = {}", name, website.name());
                    println!(
                        "governance-team-{}-description = {}\n",
                        name,
                        website.description()
                    );
                }
                for role in team.roles() {
                    roles.insert(&role.id, &role.description);
                }
            }
            for (role_id, description) in roles {
                println!("governance-role-{role_id} = {description}");
            }
        }
        RootOpts::DumpPermission { ref name } => {
            if !crate::schema::Permissions::available(data.config()).contains(name) {
                bail!("unknown permission: {}", name);
            }
            let mut allowed = crate::permissions::allowed_people(&data, name)?
                .into_iter()
                .map(|person| person.github())
                .collect::<Vec<_>>();
            allowed.sort_unstable();
            for github_username in &allowed {
                println!("{github_username}");
            }
        }
        RootOpts::DumpIndividualAccess { group_by } => {
            // user -> (repo, access)
            let mut users: HashMap<String, Vec<(String, RepoPermission)>> = HashMap::default();
            for repo in data.repos() {
                let repo_name = format!("{}/{}", repo.org, repo.name);
                for (user, access) in &repo.access.individuals {
                    users
                        .entry(user.clone())
                        .or_default()
                        .push((repo_name.clone(), access.clone()));
                }
            }
            let output: HashMap<String, Vec<(String, RepoPermission)>> = match group_by {
                DumpIndividualAccessGroupBy::Person => users,
                DumpIndividualAccessGroupBy::Repo => {
                    let mut repos: HashMap<String, Vec<(String, RepoPermission)>> = HashMap::new();
                    for (user, accesses) in users {
                        for (repo, access) in accesses {
                            repos.entry(repo).or_default().push((user.clone(), access));
                        }
                    }
                    repos
                }
            };
            let mut output = output.into_iter().collect::<Vec<_>>();
            output.sort_unstable_by_key(|(key, _)| key.clone());
            for (_, values) in output.iter_mut() {
                values.sort_unstable_by_key(|(name, _)| name.clone());
            }
            for (key, values) in output {
                println!("{key}");
                for (name, permission) in values {
                    println!("\t {name}: {permission:?}");
                }
            }
        }
        RootOpts::DumpEnvironments => {
            for repo in data.all_repos() {
                let repo_name = format!("{}/{}", repo.org, repo.name);
                if !repo.environments.is_empty() {
                    println!("{repo_name}:");
                    for (env_name, env) in &repo.environments {
                        print!("  - {env_name}");

                        // Show branches if present
                        if !env.branches.is_empty() {
                            print!(" (branches: {})", env.branches.join(", "));
                        }

                        // Show tags if present
                        if !env.tags.is_empty() {
                            print!(" (tags: {})", env.tags.join(", "));
                        }

                        println!();
                    }
                } else {
                    println!("{repo_name}: (no environments)");
                }
            }
        }
        RootOpts::FindInactiveMembers {
            team_filter,
            include_all_teams,
            cutoff_days,
        } => {
            find_inactive_members(
                InactiveTeamFilter {
                    name: team_filter,
                    include_all_teams,
                },
                cutoff_days,
            )
            .await?
        }
        RootOpts::MoveToAlumni {
            username,
            teams,
            create_pr,
        } => {
            let specific_teams = !teams.is_empty();
            let removed_teams = move_person_to_alumni(&data, &cli.data_dir, &username, teams)?;
            if !removed_teams.is_empty()
                && let Some(create_pr) = create_pr
            {
                let removed_teams_str = {
                    let mut teams = removed_teams.iter().map(|t| t.name()).collect::<Vec<_>>();
                    teams.sort();
                    teams.join(", ")
                };

                let title_suffix = if specific_teams {
                    format!(" in {removed_teams_str}")
                } else {
                    String::new()
                };
                let title = format!("Move `{username}` to alumni{title_suffix}");

                let ten_days = SignedDuration::from_hours(10 * 24);
                let date = Timestamp::now() + ten_days;
                let body = match create_pr {
                    CreateAlumniPr::Myself => {
                        format!(
                            r#"Move myself to alumni{title_suffix}.

@rustbot label +alumni
"#
                        )
                    }
                    CreateAlumniPr::External => format!(
                        r#"{title}, as they have been inactive on GitHub and Zulip for some time. This is in accordance with https://github.com/rust-lang/leadership-council/blob/main/policies/membership/auto-alumni.md.

`{username}` will be moved to alumni in the following team(s):
{}

This pull request should be left open at least for 10 days (until `{}`) to allow the contributor to respond.

CC @{username}

If you want to keep being a member of Rust teams, please let us know!

@rustbot label +alumni
"#,
                        removed_teams
                            .iter()
                            .map(|team| {
                                let mut leads = team
                                    .leads()
                                    .iter()
                                    .map(|username| format!("@{username}"))
                                    .collect::<Vec<_>>();
                                leads.sort();
                                let leads_cc = if !leads.is_empty() {
                                    format!(" (CC {})", leads.join(" "))
                                } else {
                                    String::new()
                                };

                                format!("- {}{}", team.name(), leads_cc)
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                        date.strftime("%d.%m.%Y")
                    ),
                };
                assert!(
                    Command::new("git")
                        .arg("add")
                        .arg("teams")
                        .status()?
                        .success()
                );
                assert!(
                    Command::new("git")
                        .arg("commit")
                        .arg("-m")
                        .arg(&title)
                        .status()?
                        .success()
                );

                let mut cmd = Command::new("gh");
                cmd.arg("pr")
                    .arg("create")
                    .arg("--body")
                    .arg(body)
                    .arg("--title")
                    .arg(&title)
                    .arg("--web")
                    .arg("--repo")
                    .arg("rust-lang/team");
                assert!(cmd.status()?.success());
            }
        }
        RootOpts::EncryptEmail => {
            let plain: String = dialoguer::Input::new()
                .with_prompt("Plaintext address")
                .interact_text()?;
            println!("{}", rust_team_data::email_encryption::encrypt(&plain)?);
        }
        RootOpts::DecryptEmail => {
            let encrypted: String = dialoguer::Input::new()
                .with_prompt("Encrypted address")
                .interact_text()?;
            let key = dialoguer::Password::new()
                .with_prompt("Private key")
                .interact()?;
            println!(
                "{}",
                rust_team_data::email_encryption::try_decrypt(&key, &encrypted)?
            );
        }
        RootOpts::GenerateKey => {
            let (secret, public) = rust_team_data::email_encryption::generate_x25519_keypair();
            println!("Generated keypair: secret: {} - public: {}", secret, public);
        }
        RootOpts::Archive(opts) => match opts {
            ArchiveOpts::Repo { ref name } => {
                archive_repo(&cli.data_dir, name)?;
            }
            ArchiveOpts::Team { ref name } => {
                archive_team(&cli.data_dir, name)?;
            }
        },
        RootOpts::Ci(opts) => match opts {
            CiOpts::GenerateCodeowners => generate_codeowners_file(data)?,
            CiOpts::CheckCodeowners => check_codeowners(data)?,
            CiOpts::CheckUntrackedRepos { create_missing } => {
                let result =
                    ci::check_untracked_repos(&data, &cli.data_dir, create_missing).await?;
                if result == ci::CheckUntrackedReposResult::MissingRepositoryConfigsCreated {
                    std::process::exit(2);
                }
            }
        },
        RootOpts::Sync(opts) => {
            if let Err(err) = perform_sync(opts, data).await {
                // Display shows just the first element of the chain.
                error!("failed: {err}");
                for cause in err.chain().skip(1) {
                    error!("caused by: {cause}");
                }
                std::process::exit(1);
            }
        }
    }

    Ok(())
}

fn dump_team_members(
    team: &Team,
    data: &Data,
    only_leads: bool,
    tab_offset: u8,
) -> Result<(), Error> {
    let leads = team.leads();
    let mut members = team.members(data)?.into_iter().collect::<Vec<_>>();
    members.sort_unstable();
    for member in members {
        if only_leads && !leads.contains(member) {
            continue;
        }
        println!(
            "{}{}{}",
            "\t".repeat(usize::from(tab_offset)),
            member,
            if leads.contains(member) {
                " (lead)"
            } else {
                ""
            }
        );
    }
    Ok(())
}

async fn perform_sync(opts: SyncOpts, data: Data) -> anyhow::Result<()> {
    // We pregenerate the directory here in case we need it, to make sure it lives
    // long enough.
    let source_dir = tempfile::tempdir()?;

    let team_api = match opts.source {
        DataSource::InTree => {
            // Render the current data to a temporary directory
            static_api::Generator::new(source_dir.path(), &data)?.generate()?;
            TeamApi::Prebuilt(source_dir.path().to_path_buf())
        }
        DataSource::Prebuilt { path } => TeamApi::Prebuilt(path),
        DataSource::Production => TeamApi::Production,
    };

    let mut services = opts.services;
    if services.is_empty() {
        info!("no service to synchronize specified, defaulting to all services");
        services = AVAILABLE_SERVICES
            .iter()
            .map(|s| (*s).to_string())
            .collect();
    }

    let subcmd = opts.command.unwrap_or(SyncCommand::DryRun);
    let only_print_plan = matches!(subcmd, SyncCommand::PrintPlan);
    let dry_run = only_print_plan || matches!(subcmd, SyncCommand::DryRun);

    run_sync_team(
        team_api,
        &services,
        dry_run,
        only_print_plan,
        data.get_sync_team_config()?,
    )
    .await
}
