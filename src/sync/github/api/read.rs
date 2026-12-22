use crate::sync::github::api;
use crate::sync::github::api::RepoMetadata;
use crate::sync::github::api::url::TokenType;
use crate::sync::github::api::{BranchPolicy, CustomPropertyValue, Ruleset};
use crate::sync::github::api::{
    GraphNode, GraphNodes, GraphPageInfo, HttpClient, Login, OrgAppInstallation, Repo,
    RepoAppInstallation, RepoEnvironment, RepoPermission, RepoTeam, RepoUser, RestPaginatedError,
    Team, TeamMember, TeamRole, team_node_id, url::GitHubUrl, user_node_id,
};
use crate::sync::utils::ResponseExt;
use anyhow::Context as _;
use async_trait::async_trait;
use reqwest::{Method, StatusCode};
use rust_team_data::v1::{Environment, Pages, PagesBuildType, PagesSource};
use std::collections::{HashMap, HashSet};

#[async_trait]
pub(crate) trait GithubRead {
    fn uses_pat(&self) -> bool;

    /// Get user names by user ids
    async fn usernames(&self, ids: &[u64]) -> anyhow::Result<HashMap<u64, String>>;

    /// Get the owners of an org
    async fn org_owners(&self, org: &str) -> anyhow::Result<HashSet<u64>>;

    /// Get the members of an org
    async fn org_members(&self, org: &str) -> anyhow::Result<HashMap<u64, String>>;

    /// Get the app installations of an org
    async fn org_app_installations(&self, org: &str) -> anyhow::Result<Vec<OrgAppInstallation>>;

    /// Get the repositories enabled for an app installation.
    async fn app_installation_repos(
        &self,
        installation_id: u64,
        org: &str,
    ) -> anyhow::Result<Vec<RepoAppInstallation>>;

    /// Get all teams associated with a org
    ///
    /// Returns a list of tuples of team name and slug
    async fn org_teams(&self, org: &str) -> anyhow::Result<Vec<Team>>;

    /// Get metadata of all repositories associated with a org
    ///
    /// Used as an optimization to bulk load some metadata about repositories, to avoid unnecessary
    /// point API queries.
    async fn org_repos(&self, org: &str) -> anyhow::Result<Vec<RepoMetadata>>;

    async fn team_memberships(
        &self,
        team: &Team,
        org: &str,
    ) -> anyhow::Result<HashMap<u64, TeamMember>>;

    /// The GitHub names of users invited to the given team
    async fn team_membership_invitations(
        &self,
        org: &str,
        team: &str,
    ) -> anyhow::Result<HashSet<String>>;

    /// Get a repo by org and name
    ///
    /// In addition to basic properties, also fetches its branch protections, direct
    /// collaborators (i.e., not collaborators through a repo team), ruleset IDs and environments.
    async fn repo(&self, org: &str, repo: &str) -> anyhow::Result<Option<Repo>>;

    /// Get GitHub Pages settings for a repo
    async fn repo_pages(&self, org: &str, repo: &str) -> anyhow::Result<Option<Pages>>;

    /// Get teams in a repo
    async fn repo_teams(&self, org: &str, repo: &str) -> anyhow::Result<Vec<RepoTeam>>;

    /// Get environments for a repository
    /// Returns a map of environment names to their Environment data
    async fn repo_environments(&self, repo: &Repo) -> anyhow::Result<HashMap<String, Environment>>;

    /// Get rulesets for a repository
    /// Returns a vector of rulesets
    async fn repo_rulesets(&self, repo: &Repo) -> anyhow::Result<Vec<Ruleset>>;

    /// Get the names of custom properties defined at the organization level
    async fn org_custom_property_names(&self, org: &str) -> anyhow::Result<HashSet<String>>;

    /// Get custom property values for all repositories in an organization.
    /// We load them in a batched way to reduce GitHub API calls.
    ///
    /// The key of the returned hashmap is the repository name.
    async fn org_custom_property_repo_values(
        &self,
        org: &str,
    ) -> anyhow::Result<HashMap<String, Vec<CustomPropertyValue>>>;

    async fn environment_branch_policies(
        &self,
        org: &str,
        repo: &str,
        environment: &str,
    ) -> anyhow::Result<Vec<BranchPolicy>>;
}

pub(crate) struct GitHubApiRead {
    client: HttpClient,
}

impl GitHubApiRead {
    pub(crate) fn from_client(client: HttpClient) -> anyhow::Result<Self> {
        Ok(Self { client })
    }
}

#[async_trait]
impl GithubRead for GitHubApiRead {
    fn uses_pat(&self) -> bool {
        self.client.uses_pat()
    }

    async fn usernames(&self, ids: &[u64]) -> anyhow::Result<HashMap<u64, String>> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Usernames {
            database_id: u64,
            login: String,
        }
        #[derive(serde::Serialize)]
        struct Params {
            ids: Vec<String>,
        }
        static QUERY: &str = "
            query($ids: [ID!]!) {
                nodes(ids: $ids) {
                    ... on User {
                        databaseId
                        login
                    }
                }
            }
        ";

        let mut result = HashMap::new();
        for chunk in ids.chunks(100) {
            let res: GraphNodes<Usernames> = self
                .client
                .graphql(
                    QUERY,
                    Params {
                        ids: chunk.iter().map(|id| user_node_id(*id)).collect(),
                    },
                    "rust-lang", // any of our orgs will work for this query
                )
                .await?;
            for node in res.nodes.into_iter().flatten() {
                result.insert(node.database_id, node.login);
            }
        }
        Ok(result)
    }

    async fn org_owners(&self, org: &str) -> anyhow::Result<HashSet<u64>> {
        #[derive(serde::Deserialize, Eq, PartialEq, Hash)]
        struct User {
            id: u64,
        }
        let mut owners = HashSet::new();
        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, "members?role=admin")?,
                |resp: Vec<User>| {
                    owners.extend(resp.into_iter().map(|u| u.id));
                    Ok(())
                },
            )
            .await?;
        Ok(owners)
    }

    async fn org_members(&self, org: &str) -> anyhow::Result<HashMap<u64, String>> {
        #[derive(serde::Deserialize, Eq, PartialEq, Hash)]
        struct User {
            id: u64,
            login: String,
        }
        let mut members = HashMap::new();
        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, "members")?,
                |resp: Vec<User>| {
                    for user in resp {
                        members.insert(user.id, user.login);
                    }
                    Ok(())
                },
            )
            .await?;
        Ok(members)
    }

    async fn org_app_installations(&self, org: &str) -> anyhow::Result<Vec<OrgAppInstallation>> {
        #[derive(serde::Deserialize, Debug)]
        struct InstallationPage {
            installations: Vec<OrgAppInstallation>,
        }

        let mut installations = Vec::new();

        // Without a PAT, we could use an enterprise endpoint instead, which would require an
        // organization installation token. However, that endpoint does not return the app ID, just
        // its slug. And getting the ID from the slug via the /apps/<slug> endpoint does not work
        // for private apps.
        let url = GitHubUrl::orgs(org, "installations")?
            .with_token_type(TokenType::EnterpriseOrganization);
        self.client
            .rest_paginated(&Method::GET, &url, |response: InstallationPage| {
                installations.extend(response.installations);
                Ok(())
            })
            .await?;
        Ok(installations)
    }

    async fn app_installation_repos(
        &self,
        installation_id: u64,
        org: &str,
    ) -> anyhow::Result<Vec<RepoAppInstallation>> {
        #[derive(serde::Deserialize, Debug)]
        struct InstallationPage {
            repositories: Vec<RepoAppInstallation>,
        }

        let mut installations = Vec::new();

        // For a PAT, we have to use the /user/installations/<installation_id>/repositories
        // endpoint.
        // For GH apps we have to use an enterprise endpoint instead.
        if self.client.uses_pat() {
            let url = format!("user/installations/{installation_id}/repositories");
            let url = GitHubUrl::new(&url, org);
            self.client
                .rest_paginated(&Method::GET, &url, |response: InstallationPage| {
                    installations.extend(response.repositories);
                    Ok(())
                })
                .await
                .with_context(|| {
                    format!("failed to send rest paginated request to {}", url.url())
                })?;
        } else {
            let url = GitHubUrl::new(
                &format!("enterprises/{}/apps/organizations/{org}/installations/{installation_id}/repositories",
                    self.client.github_tokens.get_enterprise_name()?
                ),
                org,
            )
            .with_token_type(TokenType::Enterprise);
            self.client
                .rest_paginated(
                    &Method::GET,
                    &url,
                    |repositories: Vec<RepoAppInstallation>| {
                        installations.extend(repositories);
                        Ok(())
                    },
                )
                .await
                .with_context(|| {
                    format!("failed to send rest paginated request to {}", url.url())
                })?;
        };

        Ok(installations)
    }

    async fn org_teams(&self, org: &str) -> anyhow::Result<Vec<Team>> {
        let mut teams = Vec::new();

        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, "teams")?,
                |resp: Vec<Team>| {
                    teams.extend(resp);
                    Ok(())
                },
            )
            .await?;

        Ok(teams)
    }

    async fn org_repos(&self, org: &str) -> anyhow::Result<Vec<RepoMetadata>> {
        let mut repos = Vec::new();

        #[derive(serde::Deserialize)]
        struct RepoData {
            name: String,
            has_pages: bool,
        }

        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, "repos")?,
                |resp: Vec<RepoData>| {
                    repos.extend(resp.into_iter().map(|r| RepoMetadata {
                        name: r.name,
                        has_pages: r.has_pages,
                    }));
                    Ok(())
                },
            )
            .await?;

        Ok(repos)
    }

    async fn team_memberships(
        &self,
        team: &Team,
        org: &str,
    ) -> anyhow::Result<HashMap<u64, TeamMember>> {
        #[derive(serde::Deserialize)]
        struct RespTeam {
            members: RespMembers,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RespMembers {
            page_info: GraphPageInfo,
            edges: Vec<RespEdge>,
        }
        #[derive(serde::Deserialize)]
        struct RespEdge {
            role: TeamRole,
            node: RespNode,
        }
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RespNode {
            database_id: u64,
            login: String,
        }
        #[derive(serde::Serialize)]
        struct Params<'a> {
            team: String,
            cursor: Option<&'a str>,
        }
        static QUERY: &str = "
            query($team: ID!, $cursor: String) {
                node(id: $team) {
                    ... on Team {
                        members(after: $cursor) {
                            pageInfo {
                                endCursor
                                hasNextPage
                            }
                            edges {
                                role
                                node {
                                    databaseId
                                    login
                                }
                            }
                        }
                    }
                }
            }
        ";

        let mut memberships = HashMap::new();
        // Return the empty HashMap on new teams from dry runs
        if let Some(id) = team.id {
            let mut page_info = GraphPageInfo::start();
            while page_info.has_next_page {
                let res: GraphNode<RespTeam> = self
                    .client
                    .graphql(
                        QUERY,
                        Params {
                            team: team_node_id(id),
                            cursor: page_info.end_cursor.as_deref(),
                        },
                        org,
                    )
                    .await?;
                if let Some(team) = res.node {
                    page_info = team.members.page_info;
                    for edge in team.members.edges.into_iter() {
                        memberships.insert(
                            edge.node.database_id,
                            TeamMember {
                                username: edge.node.login,
                                role: edge.role,
                            },
                        );
                    }
                }
            }
        }

        Ok(memberships)
    }

    async fn team_membership_invitations(
        &self,
        org: &str,
        team: &str,
    ) -> anyhow::Result<HashSet<String>> {
        let mut invites = HashSet::new();

        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, &format!("teams/{team}/invitations"))?,
                |resp: Vec<Login>| {
                    invites.extend(resp.into_iter().map(|l| l.login));
                    Ok(())
                },
            )
            .await?;

        Ok(invites)
    }

    async fn repo(&self, org: &str, repo: &str) -> anyhow::Result<Option<Repo>> {
        // We use the GraphQL API instead of REST because of
        // this bug: https://github.com/orgs/community/discussions/153258
        //
        // Rulesets exclude inherited organization/enterprise rulesets (`includeParents: false`),
        // as we only manage repository rulesets.
        // Note that parent rulesets can contain parent-only rule types, such as `workflows`,
        // so if you enable this, make sure the deserialization of the ruleset can handle all
        // organization/enterprise rule types, too.
        #[derive(serde::Serialize)]
        struct Params<'a> {
            owner: &'a str,
            name: &'a str,
            cursor: Option<&'a str>,
        }

        static QUERY: &str = r#"
            query($owner: String!, $name: String!, $cursor: String) {
                repository(owner: $owner, name: $name) {
                    databaseId
                    autoMergeAllowed
                    deleteBranchOnMerge
                    description
                    homepageUrl
                    isArchived
                    isPrivate
                    pullRequestCreationPolicy
                    branchProtectionRules(first: 100) {
                        nodes {
                            id
                            pattern
                        }
                    }
                    rulesets(first: 100, includeParents: false) {
                        pageInfo {
                            hasNextPage
                        }
                        nodes {
                            databaseId
                        }
                    }
                    environments(first: 100) {
                        pageInfo {
                            hasNextPage
                        }
                        nodes {
                            name
                            protectionRules(first: 100) {
                                nodes {
                                    type
                                }
                            }
                        }
                    }
                    collaborators(first: 100, after: $cursor, affiliation: DIRECT) {
                        pageInfo {
                            endCursor
                            hasNextPage
                        }
                        edges {
                            permission
                            node {
                                login
                            }
                        }
                    }
                }
            }
        "#;

        #[derive(serde::Deserialize)]
        struct Wrapper {
            repository: Option<RepoResponse>,
        }

        #[derive(serde::Deserialize)]
        struct BranchProtectionRules {
            nodes: Vec<BranchProtectionRule>,
        }

        #[derive(serde::Deserialize)]
        struct BranchProtectionRule {
            id: String,
            pattern: String,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Rulesets {
            page_info: GraphPageInfo,
            nodes: Vec<RulesetNode>,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RulesetNode {
            database_id: Option<u64>,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Environments {
            page_info: GraphPageInfo,
            nodes: Vec<EnvironmentNode>,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct EnvironmentNode {
            name: String,
            protection_rules: ProtectionRules,
        }

        #[derive(serde::Deserialize)]
        struct ProtectionRules {
            nodes: Vec<ProtectionRule>,
        }

        #[derive(serde::Deserialize)]
        struct ProtectionRule {
            #[serde(rename = "type")]
            rule_type: String,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Collaborators {
            page_info: GraphPageInfo,
            edges: Vec<CollaboratorEdge>,
        }

        #[derive(serde::Deserialize)]
        struct CollaboratorEdge {
            permission: CollaboratorPermission,
            node: CollaboratorNode,
        }

        #[derive(serde::Deserialize)]
        struct CollaboratorNode {
            login: String,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        enum CollaboratorPermission {
            Admin,
            Maintain,
            Write,
            Moderate,
            Triage,
            Read,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "SCREAMING_SNAKE_CASE")]
        enum PullRequestCreationPolicy {
            All,
            CollaboratorsOnly,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct RepoResponse {
            // Equivalent of `id` of the Rest API
            database_id: u64,
            auto_merge_allowed: Option<bool>,
            delete_branch_on_merge: Option<bool>,
            description: Option<String>,
            homepage_url: Option<String>,
            is_archived: bool,
            is_private: bool,
            pull_request_creation_policy: Option<PullRequestCreationPolicy>,
            branch_protection_rules: BranchProtectionRules,
            rulesets: Option<Rulesets>,
            environments: Environments,
            collaborators: Collaborators,
        }

        let mut repo_data: Option<Repo> = None;
        let mut page_info = GraphPageInfo::start();
        while page_info.has_next_page {
            let result: Option<Wrapper> = self
                .client
                .graphql_opt(
                    QUERY,
                    Params {
                        owner: org,
                        name: repo,
                        cursor: page_info.end_cursor.as_deref(),
                    },
                    org,
                )
                .await
                .with_context(|| format!("failed to retrieve repo `{org}/{repo}`"))?;

            let Some(repo_response) = result.and_then(|r| r.repository) else {
                return Ok(None);
            };

            page_info = repo_response.collaborators.page_info;
            let collaborators =
                repo_response
                    .collaborators
                    .edges
                    .into_iter()
                    .map(|edge| RepoUser {
                        name: edge.node.login,
                        permission: match edge.permission {
                            CollaboratorPermission::Admin => RepoPermission::Admin,
                            CollaboratorPermission::Maintain => RepoPermission::Maintain,
                            CollaboratorPermission::Write => RepoPermission::Write,
                            CollaboratorPermission::Moderate => RepoPermission::Moderate,
                            CollaboratorPermission::Triage => RepoPermission::Triage,
                            CollaboratorPermission::Read => RepoPermission::Read,
                        },
                    });

            match &mut repo_data {
                Some(repo_data) => repo_data.collaborators.extend(collaborators),
                None => {
                    let rulesets = repo_response.rulesets.with_context(|| {
                        format!("GitHub returned null rulesets for repo `{org}/{repo}`")
                    })?;
                    let ruleset_ids = rulesets
                        .nodes
                        .into_iter()
                        .map(|ruleset| {
                            ruleset.database_id.with_context(|| {
                                format!(
                                    "GitHub returned a ruleset without a database ID for repo `{org}/{repo}`"
                                )
                            })
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?;

                    // For simplicity, we don't paginate rulesets and environments, because no repo
                    // comes close to 100 of them. If this assumption fails, implement pagination.
                    anyhow::ensure!(
                        !rulesets.page_info.has_next_page
                            && !repo_response.environments.page_info.has_next_page,
                        "repo `{org}/{repo}` has more than 100 rulesets or environments"
                    );
                    repo_data = Some(Repo {
                        repo_id: repo_response.database_id,
                        name: repo.to_string(),
                        description: repo_response.description.unwrap_or_default(),
                        allow_auto_merge: repo_response.auto_merge_allowed,
                        delete_branch_on_merge: repo_response.delete_branch_on_merge,
                        archived: repo_response.is_archived,
                        homepage: repo_response.homepage_url,
                        org: org.to_string(),
                        private: repo_response.is_private,
                        pr_creation_policy: repo_response
                            .pull_request_creation_policy
                            .map(|policy| match policy {
                                PullRequestCreationPolicy::All => {
                                    rust_team_data::v1::PullRequestCreationPolicy::All
                                }
                                PullRequestCreationPolicy::CollaboratorsOnly => {
                                    rust_team_data::v1::PullRequestCreationPolicy::CollaboratorsOnly
                                }
                            })
                            .unwrap_or(rust_team_data::v1::PullRequestCreationPolicy::All),
                        branch_protections: repo_response
                            .branch_protection_rules
                            .nodes
                            .into_iter()
                            .map(|rule| (rule.pattern, rule.id))
                            .collect(),
                        ruleset_ids,
                        environments: repo_response
                            .environments
                            .nodes
                            .into_iter()
                            .map(|env| RepoEnvironment {
                                has_branch_policies: env
                                    .protection_rules
                                    .nodes
                                    .iter()
                                    .any(|rule| rule.rule_type == "BRANCH_POLICY"),
                                name: env.name,
                            })
                            .collect(),
                        collaborators: collaborators.collect(),
                    });
                }
            }
        }

        Ok(repo_data)
    }

    async fn repo_pages(&self, org: &str, repo: &str) -> anyhow::Result<Option<Pages>> {
        #[derive(serde::Deserialize)]
        struct PagesResponse {
            build_type: Option<PagesBuildType>,
            source: Option<PagesSource>,
        }

        let pages: Option<PagesResponse> = self
            .client
            .send_option(Method::GET, &GitHubUrl::repos(org, repo, "pages")?)
            .await?;

        let Some(pages) = pages else {
            return Ok(None);
        };

        let build_type = match pages.build_type {
            Some(build_type) => build_type,
            None if pages.source.is_some() => PagesBuildType::Legacy,
            None => {
                return Err(anyhow::anyhow!(
                    "GitHub Pages response for {org}/{repo} did not include build_type or source"
                ));
            }
        };

        let source = match build_type {
            PagesBuildType::Legacy => pages.source,
            PagesBuildType::Workflow => None,
        };

        Ok(Some(Pages { build_type, source }))
    }

    async fn repo_teams(&self, org: &str, repo: &str) -> anyhow::Result<Vec<RepoTeam>> {
        let mut teams = Vec::new();

        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::repos(org, repo, "teams")?,
                |resp: Vec<RepoTeam>| {
                    teams.extend(resp);
                    Ok(())
                },
            )
            .await?;

        Ok(teams)
    }

    async fn repo_environments(&self, repo: &Repo) -> anyhow::Result<HashMap<String, Environment>> {
        use futures_util::StreamExt;

        let (org, repo_name) = (repo.org.as_str(), repo.name.as_str());

        // For each environment, fetch deployment branch policies if they exist
        // REST API: https://docs.github.com/en/rest/deployments/branch-policies#list-deployment-branch-policies
        futures_util::stream::iter(&repo.environments)
            .then(|RepoEnvironment { name: env_name, has_branch_policies }| async move {
                let (branches, tags) = if *has_branch_policies {
                    let mut branches = Vec::new();
                    let mut tags = Vec::new();
                    let policies =
                        self.environment_branch_policies(org, repo_name, env_name).await.with_context(
                            || {
                                format!(
                                    "failed to load deployment branch policies for environment '{env_name}' in '{org}/{repo_name}'"
                                )
                            },
                        )?;
                    for p in policies {
                        match p.pattern_type.as_str() {
                            "tag" => tags.push(p.name),
                            _ => branches.push(p.name),
                        }
                    }
                    (branches, tags)
                } else {
                    (Vec::new(), Vec::new())
                };

                Ok((env_name.clone(), Environment { branches, tags }))
            })
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .collect::<anyhow::Result<HashMap<_, _>>>()
    }

    /// Fetch the full rulesets individually through the REST API.
    /// https://docs.github.com/en/rest/repos/rules#get-a-repository-ruleset
    async fn repo_rulesets(&self, repo: &Repo) -> anyhow::Result<Vec<Ruleset>> {
        let mut rulesets: Vec<Ruleset> = vec![];
        for id in &repo.ruleset_ids {
            let ruleset: api::Ruleset = self
                .client
                .req(
                    Method::GET,
                    &GitHubUrl::repos(&repo.org, &repo.name, &format!("rulesets/{id}"))?,
                )?
                .send()
                .await?
                .json_annotated()
                .await?;
            rulesets.push(ruleset);
        }

        Ok(rulesets)
    }

    async fn org_custom_property_names(&self, org: &str) -> anyhow::Result<HashSet<String>> {
        #[derive(serde::Deserialize)]
        struct PropertyDef {
            property_name: String,
        }

        // REST API endpoint for organization custom property schema
        // https://docs.github.com/en/rest/orgs/custom-properties#get-all-custom-properties-for-an-organization
        let defs: Vec<PropertyDef> = self
            .client
            .req(Method::GET, &GitHubUrl::orgs(org, "properties/schema")?)?
            .send()
            .await?
            .json_annotated()
            .await?;
        Ok(defs.into_iter().map(|d| d.property_name).collect())
    }

    async fn org_custom_property_repo_values(
        &self,
        org: &str,
    ) -> anyhow::Result<HashMap<String, Vec<CustomPropertyValue>>> {
        #[derive(serde::Deserialize)]
        struct RepoData {
            repository_name: String,
            properties: Vec<CustomPropertyValue>,
        }

        let mut repos = vec![];
        // REST API endpoint for all repository custom property values in an organization
        // https://docs.github.com/en/rest/orgs/custom-properties#list-custom-property-values-for-organization-repositories
        self.client
            .rest_paginated(
                &Method::GET,
                &GitHubUrl::orgs(org, "properties/values")?,
                |page: Vec<RepoData>| {
                    repos.extend(page);
                    Ok(())
                },
            )
            .await?;
        Ok(repos
            .into_iter()
            .map(|repo| (repo.repository_name, repo.properties))
            .collect())
    }

    async fn environment_branch_policies(
        &self,
        org: &str,
        repo: &str,
        environment: &str,
    ) -> anyhow::Result<Vec<BranchPolicy>> {
        #[derive(serde::Deserialize)]
        struct BranchPoliciesResponse {
            branch_policies: Vec<BranchPolicy>,
        }

        let mut policies = Vec::new();
        let url = GitHubUrl::repos(
            org,
            repo,
            &format!("environments/{environment}/deployment-branch-policies"),
        )?;

        if let Err(err) = self
            .client
            .rest_paginated(&Method::GET, &url, |resp: BranchPoliciesResponse| {
                policies.extend(resp.branch_policies);
                Ok(())
            })
            .await
        {
            match err {
                // If the environment doesn't have branch policies, GitHub returns a 404.
                // In this case, we return an empty list of policies.
                RestPaginatedError::Http {
                    status: StatusCode::NOT_FOUND,
                    ..
                } => return Ok(policies),
                other => {
                    return Err(anyhow::Error::from(other)).with_context(|| {
                        format!(
                            "failed to fetch deployment branch policies for environment '{environment}' in '{org}/{repo}'"
                        )
                    });
                }
            }
        }

        Ok(policies)
    }
}
