use crate::data::Data;
use crate::schema;
use crate::schema::{
    Bot, BypassApp, Email, Permissions, PullRequestCreationPolicy, Repo, RepoPermission, TeamKind,
    ZulipMember,
};
use anyhow::{Context as _, Error, ensure};
use indexmap::IndexMap;
use log::info;
use rust_team_data::v1;
use rust_team_data::v1::{
    BranchProtectionMode, Crate, CrateTeamOwner, GoogleWorkspace, Krate, RepoMember,
};
use std::collections::HashMap;
use std::path::Path;

pub(crate) struct Generator<'a> {
    dest: &'a Path,
    data: &'a Data,
}

impl<'a> Generator<'a> {
    pub(crate) fn new(dest: &'a Path, data: &'a Data) -> Result<Generator<'a>, Error> {
        if dest.is_dir() {
            std::fs::remove_dir_all(dest)?;
        }
        std::fs::create_dir_all(dest)?;

        Ok(Generator { dest, data })
    }

    pub(crate) fn generate(&self) -> Result<(), Error> {
        self.generate_teams()?;
        self.generate_repos()?;
        self.generate_repos_metadata()?;
        self.generate_lists()?;
        self.generate_zulip_groups()?;
        self.generate_zulip_streams()?;
        self.generate_permissions()?;
        self.generate_rfcbot()?;
        self.generate_zulip_map()?;
        self.generate_people()?;
        self.generate_crates()?;
        self.generate_index_html()?;
        Ok(())
    }

    /// Returns an iterator (repository, archived).
    fn all_repos(&self) -> impl Iterator<Item = (&Repo, bool)> {
        self.data
            .repos()
            .map(|repo| (repo, false))
            .chain(self.data.archived_repos().map(|repo| (repo, true)))
    }

    fn generate_repos(&self) -> Result<(), Error> {
        let mut repos: IndexMap<String, Vec<v1::Repo>> = IndexMap::new();
        let repo_iter = self.all_repos();

        for (r, archived) in repo_iter {
            let branch_protections: Vec<_> = r
                .rulesets
                .iter()
                .map(|b| v1::BranchProtection {
                    pattern: b.pattern.clone(),
                    target: match b.target {
                        schema::ProtectionTarget::Branch => v1::ProtectionTarget::Branch,
                        schema::ProtectionTarget::Tag => v1::ProtectionTarget::Tag,
                    },
                    name: b.name.clone(),
                    dismiss_stale_review: b.dismiss_stale_review,
                    require_conversation_resolution: b.require_conversation_resolution,
                    require_code_owner_review: b.require_code_owner_review,
                    require_linear_history: b.require_linear_history,
                    mode: if b.pr_required {
                        BranchProtectionMode::PrRequired {
                            ci_checks: b.ci_checks.clone(),
                            required_approvals: b.required_approvals.unwrap_or(1),
                        }
                    } else {
                        BranchProtectionMode::PrNotRequired
                    },
                    allowed_merge_teams: b.allowed_merge_teams.clone(),
                    bypass_apps: Self::convert_bypass_apps(&b.bypass_apps),
                    require_up_to_date_branches: b.require_up_to_date_branches,
                    merge_queue: b.merge_queue.enabled,
                    merge_queue_method: b.merge_queue.method.into(),
                    merge_queue_max_entries_to_build: b.merge_queue.max_entries_to_build,
                    merge_queue_min_entries_to_merge_wait_minutes: b
                        .merge_queue
                        .min_entries_to_merge_wait_minutes,
                    merge_queue_max_entries_to_merge: b.merge_queue.max_entries_to_merge,
                    merge_queue_check_response_timeout_minutes: b
                        .merge_queue
                        .check_response_timeout_minutes,
                    prevent_creation: b.prevent_creation,
                    prevent_update: b.prevent_update,
                    prevent_deletion: b.prevent_deletion,
                    prevent_force_push: b.prevent_force_push,
                    // This field is empty for retrocompatibility with triagebot
                    merge_bots: vec![],
                })
                .collect();
            let merges_managed_by_bors = self.data.bors_performs_merges(r);
            let repo = v1::Repo {
                org: r.org.clone(),
                name: r.name.clone(),
                description: r.description.clone(),
                homepage: r.homepage.clone(),
                private: r.private_non_synced.unwrap_or(false),
                bots: r
                    .bots
                    .iter()
                    .map(|b| match b {
                        Bot::Bors => v1::Bot::Bors,
                        Bot::Highfive => v1::Bot::Highfive,
                        Bot::Rustbot => v1::Bot::Rustbot,
                        Bot::Rfcbot => v1::Bot::Rfcbot,
                        Bot::Craterbot => v1::Bot::Craterbot,
                        Bot::LogAnalyzer => v1::Bot::LogAnalyzer,
                        Bot::Datadog => v1::Bot::Datadog,
                        Bot::Renovate => v1::Bot::Renovate,
                        Bot::ForkingRenovate => v1::Bot::ForkingRenovate,
                        Bot::HerokuDeployAccess => v1::Bot::HerokuDeployAccess,
                        Bot::RustTimer => v1::Bot::RustTimer,
                    })
                    .collect(),
                teams: {
                    let mut teams = Vec::new();
                    for (team_name, permission) in &r.access.teams {
                        let permission = match permission {
                            RepoPermission::Admin => v1::RepoPermission::Admin,
                            RepoPermission::Write => v1::RepoPermission::Write,
                            RepoPermission::Maintain => v1::RepoPermission::Maintain,
                            RepoPermission::Triage => v1::RepoPermission::Triage,
                            RepoPermission::Moderate => v1::RepoPermission::Moderate,
                            RepoPermission::Read => v1::RepoPermission::Read,
                        };

                        // Look up the team by name and get all its GitHub teams
                        let team = self.data.team(team_name).with_context(|| {
                            format!("failed to find team '{team_name}' in teams directory")
                        })?;
                        let github_teams = team.github_teams(self.data).with_context(|| {
                            format!("failed to get GitHub teams for '{team_name}'")
                        })?;
                        for gh_team in github_teams {
                            if gh_team.org == r.org {
                                let new_team = v1::RepoTeam {
                                    name: gh_team.name.to_string(),
                                    permission: permission.clone(),
                                };
                                teams.push(new_team);
                            }
                        }
                    }
                    teams.sort_by_key(|t| t.name.clone());
                    teams
                },
                members: {
                    let mut members: Vec<RepoMember> = r
                        .access
                        .individuals
                        .iter()
                        .map(|(name, permission)| {
                            let permission = match permission {
                                RepoPermission::Admin => v1::RepoPermission::Admin,
                                RepoPermission::Write => v1::RepoPermission::Write,
                                RepoPermission::Maintain => v1::RepoPermission::Maintain,
                                RepoPermission::Triage => v1::RepoPermission::Triage,
                                RepoPermission::Moderate => v1::RepoPermission::Moderate,
                                RepoPermission::Read => v1::RepoPermission::Read,
                            };
                            v1::RepoMember {
                                name: name.clone(),
                                permission,
                            }
                        })
                        .collect();
                    members.sort_by_key(|m| m.name.clone());
                    members
                },
                branch_protections,
                crates: {
                    r.crates_io
                        .iter()
                        .flat_map(|p| {
                            p.crates.iter().map(|krate| {
                                let mut team_owners = vec![];
                                for team in &p.teams {
                                    let Some(team) = self.data.team(team) else {
                                        return Err(anyhow::anyhow!("Cannot find team `{team}` that should own krate `{krate}`"))
                                    };
                                    let github_teams =
                                        team.github_teams(self.data).with_context(|| {
                                            format!("failed to get GitHub teams for `{}`", team.name())
                                        })?.into_iter()
                                            .filter(|team| team.org == r.org)
                                            .map(|team| CrateTeamOwner {
                                                org: team.org.to_owned(),
                                                name: team.name.to_owned(),
                                            });
                                    team_owners.extend(github_teams);
                                }
                                let crates_io_publishing = if let Some(workflow) = &p.workflow_filename {
                                    let environment = p.environment.clone().expect("Missing publish environment when publish workflow is configured");
                                    Some(v1::CratesIoPublishing {
                                        workflow_file: workflow.clone(),
                                        environment
                                    })
                                } else {
                                    None
                                };

                                Ok(v1::Crate {
                                    name: krate.to_string(),
                                    crates_io_publishing,
                                    trusted_publishing_only: true,
                                    teams: team_owners,
                                })
                            })
                        })
                        .collect::<anyhow::Result<Vec<Crate>>>()?
                },
                environments: {
                    let mut envs: Vec<_> = r
                        .environments
                        .iter()
                        .map(|(name, env)| {
                            (
                                name.clone(),
                                v1::Environment {
                                    branches: env.branches.clone(),
                                    tags: env.tags.clone(),
                                },
                            )
                        })
                        .collect();
                    envs.sort_by(|a, b| a.0.cmp(&b.0));
                    envs.into_iter().collect()
                },
                pages: convert_pages(r)?,
                archived,
                auto_merge_enabled: !merges_managed_by_bors,
                delete_branch_on_merge: r.delete_branch_on_merge,
                pr_creation_policy: match r.pr_creation_policy {
                    PullRequestCreationPolicy::All => v1::PullRequestCreationPolicy::All,
                    PullRequestCreationPolicy::Collaborators => {
                        v1::PullRequestCreationPolicy::CollaboratorsOnly
                    }
                },
                custom_properties: {
                    let mut properties = r.custom_properties.clone();
                    if r.org != "rust-lang"
                        || archived
                        || self
                            .data
                            .config()
                            .crabwatch_deny_list()
                            .contains(&format!("{}/{}", r.org, r.name))
                    {
                        properties.remove("crabwatch");
                    } else {
                        properties.insert("crabwatch".to_string(), true.into());
                    }
                    properties.into_iter().collect()
                },
            };

            self.add(&format!("v1/repos/{}.json", r.name), &repo)?;
            repos.entry(r.org.clone()).or_default().push(repo);
        }
        repos
            .values_mut()
            .for_each(|r| r.sort_by(|r1, r2| r1.name.cmp(&r2.name)));

        self.add("v1/repos.json", &v1::Repos { repos })?;
        Ok(())
    }

    fn generate_repos_metadata(&self) -> Result<(), Error> {
        let mut repos: IndexMap<String, Vec<v1::RepoMetadata>> = IndexMap::new();
        let repo_iter = self.all_repos();

        for (r, archived) in repo_iter {
            let repo = v1::RepoMetadata {
                org: r.org.clone(),
                name: r.name.clone(),
                private: r.private_non_synced.unwrap_or(false),
                archived,
            };
            repos.entry(r.org.clone()).or_default().push(repo);
        }
        repos
            .values_mut()
            .for_each(|r| r.sort_by(|r1, r2| r1.name.cmp(&r2.name)));

        self.add("v1/repos-metadata.json", &v1::ReposMetadata { repos })?;
        Ok(())
    }

    fn convert_bypass_apps(apps: &[BypassApp]) -> Vec<v1::MergeBot> {
        apps.iter()
            .map(|app| match app {
                BypassApp::Bors => v1::MergeBot::Bors,
                BypassApp::WorkflowsCratesIo => v1::MergeBot::WorkflowsCratesIo,
                BypassApp::PromoteRelease => v1::MergeBot::PromoteRelease,
                BypassApp::Triagebot => v1::MergeBot::Triagebot,
            })
            .collect()
    }

    fn generate_teams(&self) -> Result<(), Error> {
        let teams = convert_teams(self.data, self.data.teams())?;
        for (name, team) in &teams {
            self.add(&format!("v1/teams/{name}.json"), team)?;
        }
        self.add("v1/teams.json", &v1::Teams { teams })?;

        let archived_teams = convert_teams(self.data, self.data.archived_teams())?;
        for (name, team) in &archived_teams {
            self.add(&format!("v1/archived-teams/{name}.json"), team)?;
        }
        self.add(
            "v1/archived-teams.json",
            &v1::Teams {
                teams: archived_teams,
            },
        )?;
        Ok(())
    }

    fn generate_lists(&self) -> Result<(), Error> {
        let mut lists = IndexMap::new();

        for list in self.data.lists()?.values() {
            let mut members = list.emails().to_vec();
            members.sort();
            lists.insert(
                list.address().to_string(),
                v1::List {
                    address: list.address().to_string(),
                    members,
                },
            );
        }

        lists.sort_keys();
        self.add("v1/lists.json", &v1::Lists { lists })?;
        Ok(())
    }

    fn generate_zulip_groups(&self) -> Result<(), Error> {
        let mut groups = IndexMap::new();

        for group in self.data.zulip_groups()?.values() {
            let mut members = group.members().to_vec();
            members.sort();
            groups.insert(
                group.name().to_string(),
                v1::ZulipGroup {
                    name: group.name().to_string(),
                    members: members
                        .into_iter()
                        .filter_map(|m| match m {
                            ZulipMember::MemberWithId { zulip_id, .. } => {
                                Some(v1::ZulipGroupMember::Id(zulip_id))
                            }
                            ZulipMember::JustId(zulip_id) => {
                                Some(v1::ZulipGroupMember::Id(zulip_id))
                            }
                            ZulipMember::MemberWithoutId { .. } => None,
                        })
                        .collect(),
                },
            );
        }

        groups.sort_keys();
        self.add("v1/zulip-groups.json", &v1::ZulipGroups { groups })?;
        Ok(())
    }

    fn generate_zulip_streams(&self) -> Result<(), Error> {
        let mut streams = IndexMap::new();

        for stream in self.data.zulip_streams()?.values() {
            let mut members = stream.members().to_vec();
            members.sort();
            streams.insert(
                stream.name().to_string(),
                v1::ZulipStream {
                    name: stream.name().to_string(),
                    members: members
                        .into_iter()
                        .filter_map(|m| match m {
                            ZulipMember::MemberWithId { zulip_id, .. } => {
                                Some(v1::ZulipStreamMember::Id(zulip_id))
                            }
                            ZulipMember::JustId(zulip_id) => {
                                Some(v1::ZulipStreamMember::Id(zulip_id))
                            }
                            ZulipMember::MemberWithoutId { .. } => None,
                        })
                        .collect(),
                    public_history: stream.public_history(),
                },
            );
        }

        streams.sort_keys();
        self.add("v1/zulip-streams.json", &v1::ZulipStreams { streams })?;
        Ok(())
    }

    fn generate_permissions(&self) -> Result<(), Error> {
        for perm in &Permissions::available(self.data.config()) {
            let allowed = crate::permissions::allowed_people(self.data, perm)?;
            let mut github_users = allowed
                .iter()
                .map(|p| p.github().to_string())
                .collect::<Vec<_>>();
            let mut github_ids = allowed.iter().map(|p| p.github_id()).collect::<Vec<_>>();

            let mut discord_ids = allowed
                .iter()
                .filter_map(|p| p.discord_id())
                .collect::<Vec<_>>();

            github_users.sort();
            github_ids.sort_unstable();
            discord_ids.sort_unstable();

            let mut people = allowed
                .iter()
                .map(|p| v1::PermissionPerson {
                    name: p.name().into(),
                    github: p.github().into(),
                    github_id: p.github_id(),
                })
                .collect::<Vec<_>>();

            // The sort operation here is necessary to ensure a stable output for the snapshot tests.
            people.sort();

            self.add(
                &format!("v1/permissions/{}.json", perm.replace('-', "_")),
                &v1::Permission {
                    people,
                    github_users,
                    github_ids,
                    discord_ids,
                },
            )?;
        }
        Ok(())
    }

    fn generate_rfcbot(&self) -> Result<(), Error> {
        let mut teams = IndexMap::new();

        for team in self.data.teams() {
            if let Some(rfcbot) = team.rfcbot_data() {
                let mut members = team
                    .members(self.data)?
                    .into_iter()
                    .map(|s| s.to_string())
                    .filter(|member| !rfcbot.exclude_members.contains(member))
                    .collect::<Vec<_>>();
                members.sort();
                teams.insert(
                    rfcbot.label.clone(),
                    v1::RfcbotTeam {
                        name: rfcbot.name.clone(),
                        ping: rfcbot.ping.clone(),
                        members,
                    },
                );
            }
        }

        teams.sort_keys();

        let mut all_members = self
            .data
            .active_members()?
            .into_iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        all_members.sort();

        self.add("v1/rfcbot.json", &v1::Rfcbot { teams, all_members })?;
        Ok(())
    }

    fn generate_zulip_map(&self) -> Result<(), Error> {
        let mut zulip_people = IndexMap::new();

        for person in self.data.people() {
            if let Some(zulip_id) = person.zulip_id() {
                zulip_people.insert(zulip_id, person.github_id());
            }
        }

        zulip_people.sort_keys();
        self.add(
            "v1/zulip-map.json",
            &v1::ZulipMapping {
                users: zulip_people,
            },
        )?;
        Ok(())
    }

    fn generate_people(&self) -> Result<(), Error> {
        let mut people = IndexMap::new();

        for person in self.data.people() {
            people.insert(
                person.github().into(),
                v1::Person {
                    name: person.name().into(),
                    email: match person.email() {
                        Email::Missing | Email::Disabled => None,
                        Email::Present(s) => Some(s.into()),
                    },
                    github_id: person.github_id(),
                    github_sponsors: person.has_github_sponsors(),
                },
            );
        }

        people.sort_keys();

        self.add("v1/people.json", &v1::People { people })?;

        Ok(())
    }

    fn generate_crates(&self) -> Result<(), Error> {
        let mut crates = IndexMap::new();

        for repo in self.data.repos() {
            for crates_io_conf in &repo.crates_io {
                // Note: validation should check that crates are unique
                for krate in &crates_io_conf.crates {
                    crates.insert(
                        krate.clone(),
                        Krate {
                            name: krate.clone(),
                            teams: crates_io_conf.teams.clone(),
                        },
                    );
                }
            }
        }

        crates.sort_by(|k1, _, k2, _| k1.cmp(k2));

        self.add("v1/crates.json", &v1::Crates { crates })?;

        Ok(())
    }

    fn generate_index_html(&self) -> Result<(), Error> {
        const CONTENT: &[u8] = b"\
            <!DOCTYPE html>\n\
            <meta charset=\"utf-8\">\n\
            <p>See <a href=\"https://github.com/rust-lang/team\">rust-lang/team</a>.</p>\n\
        ";

        // GitHub has a security issue where a domain can point to GitHub Pages without any
        // repository attached to it. In that case, anyone can attach their own (malicious)
        // repo to the domain, effectively taking over it.
        //
        // This is not a problem for us, because team-api.infra.rust-lang.org does have content
        // (generated by this module!). Unfortunately, when there is no repo attached to a domain
        // GitHub serves the same 404 page as if there is no index.html file. This leads to *many*
        // people running automated scanners and emailing security@rust-lang.org claiming they
        // found a severe vulnerability and asking for a bounty.
        //
        // So let's just generate an index.html and reduce the volume of bogus reports.

        info!("writing index.html...");
        self.write("index.html", CONTENT)
    }

    fn add<T>(&self, path: &str, obj: &T) -> Result<(), Error>
    where
        T: serde::Serialize + serde::de::DeserializeOwned + PartialEq,
    {
        info!("writing API object {path}...");
        let json = serde_json::to_string_pretty(obj)? + "\n";
        self.write(path, json.as_bytes())?;

        let obj2: T =
            serde_json::from_str(&json).with_context(|| format!("failed to deserialize {path}"))?;
        ensure!(
            *obj == obj2,
            "deserializing {path} produced a different result than what was serialized",
        );

        Ok(())
    }

    fn write(&self, path: &str, bytes: &[u8]) -> Result<(), Error> {
        let dest = self.dest.join(path);
        if let Some(parent) = dest.parent()
            && !parent.exists()
        {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dest, bytes)?;
        Ok(())
    }
}

fn convert_pages(repo: &schema::Repo) -> Result<Option<v1::Pages>, Error> {
    let Some(pages) = repo.normalized_pages()? else {
        return Ok(None);
    };

    let (build_type, source) = match pages {
        schema::Pages::Legacy { branch, path } => (
            v1::PagesBuildType::Legacy,
            Some(v1::PagesSource {
                branch: branch.to_string(),
                path: path.to_string(),
            }),
        ),
        schema::Pages::Workflow => (v1::PagesBuildType::Workflow, None),
    };

    Ok(Some(v1::Pages { build_type, source }))
}

fn convert_teams<'a>(
    data: &Data,
    teams: impl Iterator<Item = &'a schema::Team>,
) -> anyhow::Result<IndexMap<String, v1::Team>> {
    let mut team_map = IndexMap::new();

    for team in teams {
        let mut website_roles = HashMap::new();
        for member in team.explicit_members().iter().cloned() {
            website_roles.insert(member.github, member.roles);
        }
        for alum in team.explicit_alumni().iter().cloned() {
            website_roles.insert(alum.github, alum.roles);
        }

        let leads = team.leads();
        let mut members = Vec::new();
        for github_name in team.members(data)? {
            if let Some(person) = data.person(github_name) {
                members.push(v1::TeamMember {
                    name: person.name().into(),
                    github: (*github_name).into(),
                    github_id: person.github_id(),
                    is_lead: leads.contains(github_name),
                    roles: website_roles.get(github_name).cloned().unwrap_or_default(),
                    google_workspace: person
                        .google_workspace()
                        .cloned()
                        .map(GoogleWorkspace::from),
                });
            }
        }
        members.sort_by_key(|member| member.github.to_lowercase());
        members.sort_by_key(|member| !member.is_lead);

        let mut alumni = Vec::new();
        for alum in team.explicit_alumni() {
            if let Some(person) = data.person(&alum.github) {
                alumni.push(v1::TeamMember {
                    name: person.name().into(),
                    github: alum.github.to_string(),
                    github_id: person.github_id(),
                    is_lead: false,
                    roles: website_roles
                        .get(alum.github.as_str())
                        .cloned()
                        .unwrap_or_default(),
                    google_workspace: person
                        .google_workspace()
                        .cloned()
                        .map(GoogleWorkspace::from),
                });
            }
        }
        alumni.sort_by_key(|member| member.github.to_lowercase());

        let mut github_teams = team.github_teams(data)?;
        github_teams.sort();

        let team_data = v1::Team {
            name: team.name().into(),
            kind: match team.kind() {
                TeamKind::Team => v1::TeamKind::Team,
                TeamKind::WorkingGroup => v1::TeamKind::WorkingGroup,
                TeamKind::ProjectGroup => v1::TeamKind::ProjectGroup,
                TeamKind::MarkerTeam => v1::TeamKind::MarkerTeam,
            },
            subteam_of: team.subteam_of().map(|st| st.into()),
            top_level: team.top_level(),
            members,
            alumni,
            github: Some(v1::TeamGitHub {
                teams: github_teams
                    .into_iter()
                    .map(|team| v1::GitHubTeam {
                        org: team.org.to_string(),
                        name: team.name.to_string(),
                        can_ping: team.can_ping,
                        members: team.members.into_iter().map(|(_, id)| id).collect(),
                    })
                    .collect::<Vec<_>>(),
            })
            .filter(|gh| !gh.teams.is_empty()),
            website_data: team.website_data().map(|ws| v1::TeamWebsite {
                name: ws.name().into(),
                description: ws.description().into(),
                page: ws.page().unwrap_or_else(|| team.name()).into(),
                email: ws.email().map(|e| e.into()),
                repo: ws.repo().map(|e| e.into()),
                zulip_stream: ws.zulip_stream().map(|s| s.into()),
                matrix_room: ws.matrix_room().map(|s| s.into()),
                weight: ws.weight(),
            }),
            roles: team
                .roles()
                .iter()
                .map(|role| v1::MemberRole {
                    id: role.id.clone(),
                    description: role.description.clone(),
                })
                .collect(),
            google_workspace_saml_group: team.google_workspace_saml_group(),
        };
        team_map.insert(team.name().into(), team_data);
    }

    team_map.sort_keys();
    Ok(team_map)
}
