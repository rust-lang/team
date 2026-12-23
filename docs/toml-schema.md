# TOML schema reference

## People

Every member of a Rust team is represented by a file in the `people` directory.
The file structure is this:

```toml
name = "John Doe"  # Display name of the person for the website (required)
github = "johndoe"  # GitHub username of the person (required)
github-id = 123456  # GitHub ID of the person (required)
zulip-id = 123456   # Zulip ID of the person (required)
discord-id = 123456 # Discord ID of the person (optional)
# You can also set `email = false` to explicitly disable the email for the user.
# This will, for example, avoid adding the person to the mailing lists.
# Note: if you need Google SSO access, this field is mandatory
email = "john@doe.com"  # Email address used for mailing lists (optional)
irc = "jdoe"  # Nickname of the person on IRC, if different than the GitHub one (optional)
matrix = "@john:doe.com" # Matrix username (MXID) of the person (optional)

# Optional, available for members who want to use `team` to host and share attestation and certificates
# extracted from hardware security keys like YubiKeys
# These files will live at hardware-keys/<key-id> folder
#
# Consider using the serial number of your hardware key as its unique identifier,
# especially if you own 2+ keys
# See https://forge.rust-lang.org/infra/docs/hardware-security-keys.html
hardware-keys = ["key-id"]

[funding]
# Optional, specify that you have GitHub Sponsors enabled and you
# are looking for sponsors to fund your work on Rust.
github-sponsors = true

[permissions]
# Optional, see the permissions documentation

[google-workspace]
# Optional, available only for users who require managed infrastructure access
# See https://forge.rust-lang.org/infra/docs
first-name = "John"  # Your first name
last-name = "Doe"   # Your last name or preferred surname
account-handle = "john.doe" # The handle to define a @rust-lang.org account (e.g. john.doe@rust-lang.org)
```

The file must be named the same as the GitHub username.

## Teams

Each Rust team or working group is represented by a file in the `teams`
directory. The structure of the file is this:

```toml
name = "overlords"  # Name of the team, used for GitHub (required)
subteam-of = "gods"  # Name of the parent team of this team (optional)
# Set this to `true` if it is a top-level team, with a representative on the leadership-council.
top-level = true

# The kind of the team (optional). Could be:
# - team (default)
# - working-group
# - project-group
# - marker-team
kind = "working-group"

# Optional, defaults to false.
# Set this field to true to grant team members access to specific infrastructure systems via Google Groups.
# See https://forge.rust-lang.org/infra/docs
google-workpace-saml-group = false

[people]
# Leads of the team, can be more than one and must be members of the team.
# Required, but it can be empty
leads = ["bors"]
# Members of the team, can be empty
members = [
    "bors",
    "rust-highfive",
    "rfcbot",
    "craterbot",
    "rust-timer",
    # Any subset of members may hold custom roles, beyond "Team leader" which is
    # controlled by the `leads` array above. Members with roles are written
    # using an inline table as follows. A simple string member like "bors" is
    # equivalent to {github = "bors", roles = []}. The strings in `roles` must
    # be present as the `id` of some role in [[roles]] section below.
    { github = "Crab01", roles = ["cohost"] },
    { github = "Crab02", roles = ["cohost"] },
]
# Past members of the team. They will not be considered as part of the team,
# but they will be recognized on the website.
#
# Most teams are required to have this alumni key, even if its value is an empty
# array. It is only optional in teams with kind="marker-team", and in teams
# which comprise only members of other teams via include-team-leads or similar.
alumni = [
    "buildbot",
]
# Optional, name of other teams whose members will be included as members of this team.
# Defaults to empty.
included-teams = []

# Include all members of all other teams. Optional, defaults to false.
# DO NOT USE, this is intended only for the `all` team.
# Include "all" in `included-teams` instead.
include-all-team-members = false
# Include all team leads. Optional, defaults to false.
# DO NOT USE, this is intended only for the `leads` team.
# Include "leads" in `included-teams` instead.
include-team-leads = false
# Include all working group leads. Optional, defaults to false.
# DO NOT USE, this is intended only for the `wg-leads` team.
# Include "wg-leads" in `included-teams` instead.
include-wg-leads = false
# Include all project group leads. Optional, defaults to false.
# DO NOT USE, this is intended only for the `project-group-leads` team.
# Include "project-group-leads" in `included-teams` instead.
include-project-group-leads = false
# Include all alumni. Optional, defaults to false.
# DO NOT USE, this is intended only for the `alumni` team.
# Include "alumni" in `included-teams` instead.
include-all-alumni = false

[permissions]
# Optional, applies to all team members. See the permissions documentation

[leads-permissions]
# Optional, applies only to team leads. See the permissions documentation

# Configure the GitHub integration
# This is optional, and if missing the team won't be synchronized with GitHub
[[github]]
team-name = "overlords-team"  # The name of the GitHub team (optional)
orgs = ["rust-lang"]  # Organizations to create the team in (required)
# Send notifications when this team is at-mentioned (optional)
can-ping = true
# Include members of these Rust teams in this GitHub team (optional)
extra-teams = ["bots-nursery"]

# Configures integration with rfcbot.
[rfcbot]
# The GitHub label to use for the team.
label = "T-cargo"
# The name of the team to be displayed by rfcbot.
name = "Cargo"
# The GitHub team to tag in a GitHub comment.
ping = "rust-lang/cargo"
# Team members to be excluded from FCPs
exclude-members = ["some-team-member"]

# Information about the team to display on the www.rust-lang.org website (required except marker teams).
[website]
# The name of the team to display on the website (required).
name = "Language team"
# A short description of the team (required).
description = "Designing and helping to implement new language features"
# The web page where this will appear, for example https://www.rust-lang.org/governance/teams/lang
# Defaults to the name of the team (defined at the top of this file).
# Subteams do not get a separate page. Only teams and working groups have pages.
page = "lang"
# The email address to contact the team.
email = "example@rust-lang.org"
# The GitHub repository where this team does their work.
repo = "http://github.com/rust-lang/lang-team"
# The name of the team's stream on Zulip.
zulip-stream = "t-lang"
# An alias for the team's matrix room.
matrix-room = "#t-lang:matrix.org"
# An integer to influence the sort order of team in the teams list.
# They are sorted in descending order, so very large positive values are
# first, and very negative values are last.
# Default is 0.
weight = -100

# Customized roles held by a subset of the team's members, beyond "Team leader"
# which is rendered automatically for members of the `leads` array.
[[roles]]
# Kebab-case id for the role. This serves as a key for translations.
id = "cohost"
# Text to appear on the website beneath the team member's name and GitHub handle.
description = "Co-host"

# Define the mailing lists used by the team
# It's optional, and there can be more than one
[[lists]]
# The email address of the list (required)
address = "overlords@rust-lang.org"
# This can be set to false to avoid including all the team members in the list
# It's useful if you want to create the list with a different set of members
# It's optional, and the default is `true`.
include-team-members = true
# Include all members of the team's subteams (optional - default `false`)
include-subteam-members = false
# Include the following extra people in the mailing list. Their email address
# will be fetched from their TOML in people/ (optional).
extra-people = [
    "alexcrichton",
]
# Include the following email addresses in the mailing list (optional).
extra-emails = [
    "noreply@rust-lang.org",
]
# Include all the members of the following teams in the mailing list
# (optional).
extra-teams = [
    "bots-nursery",
]

# Define the Zulip groups used by the team
# It's optional, and there can be more than one
[[zulip-groups]]
# The name of the Zulip group (required)
name = "T-overlords"
# This can be set to false to avoid including all the team members in the group
# It's useful if you want to create the group with a different set of members
# It's optional, and the default is `true`.
include-team-members = true
# Include the following extra people in the Zulip group. Their email address
# or Zulip id will be fetched from their TOML in people/ (optional).
extra-people = [
    "alexcrichton",
]
# Include the following Zulip ids in the Zulip group (optional).
extra-zulip-ids = [
    1234
]
# Include all the members of the following teams in the Zulip group
# (optional).
extra-teams = [
    "bots-nursery",
]
# Exclude the following people in the Zulip group (optional).
excluded-people = [
    "rylev",
]

# Define the Zulip streams used by the team.
# It's optional, and there can be more than one.
# Please refer to the Configuring Zulip streams subsection
# below for more details.
#
# This will remove anyone who isn't in the team from the stream
# so it should only be used for private streams at the moment.
[[zulip-streams]]
# The name of the Zulip stream (required)
name = "t-overlords/private"
# Whether newly subscribed members can access messages sent before they joined
# the stream. This is optional. If omitted, the current setting is left
# unchanged.
public-history = false
# This can be set to false to avoid including all the team members in the stream
# It's useful if you want to create the stream with a different set of members
# It's optional, and the default is `true`.
include-team-members = true
# Include the following extra people in the Zulip stream. Their email address
# or Zulip id will be fetched from their TOML in people/ (optional).
extra-people = [
    "alexcrichton",
]
# Include the following Zulip ids in the Zulip stream (optional).
extra-zulip-ids = [
    1234
]
# Include all the members of the following teams in the Zulip stream
# (optional).
extra-teams = [
    "bots-nursery",
]
# Exclude the following people in the Zulip stream (optional).
excluded-people = [
    "rylev",
]
```

The `public-history` option corresponds to Zulip's
[`history_public_to_subscribers` channel setting](https://zulip.com/api/update-stream#parameter-history_public_to_subscribers).

### Configuring Zulip streams

> [!TIP]
>
> The `[[zulip-stream]]` configuration is only suitable for managing membership
> and thus access of **private** Zulip streams, as otherwise public streams need
> no such managing.

To let the `team` repository automation manage the membership and access of a
private Zulip stream, there are two scenarios:

1. The private Zulip stream is pre-existing.
2. The private Zulip stream does not yet exist.

#### Case 1: Pre-existing private Zulip stream

An existing member of the private Zulip stream must manually invite [Rust Owner
Account] to the private stream. This is because even owners of the Zulip
instance cannot access private streams unless invited, and so even `infra-admin`s
cannot perform this action for privacy reasons.

> [!WARNING]
>
> Please double-check that the Rust Owner Account Zulip user being invited has
> the "Owner" role -- and is not an impersonating user.

#### Case 2: The private Zulip stream does not yet exist

In this case, no manual intervention is necessary, because [Rust Owner Account]
can be added alongside stream creation.

[Rust Owner Account]: https://rust-lang.zulipchat.com/#user/494485

## Permissions

Permissions can be applied either to a single person or to a whole team, and
they grant access to some pieces of rust-lang tooling. The following
permissions are available:

```toml
[permissions]
# All permissions are optional, including the `permissions` section

# Grants access to the @rust-timer GitHub bot
perf = true
# Grants access to the @craterbot GitHub bot
crater = true
# Grants admin access on crates.io
crates-io-admin = true
# Grants `@bors r+` rights in the repo `rust-lang/some-repo`
bors.some-repo.review = true
# Grants `@bors try` rights in the repo `rust-lang/some-repo`.
# This is a subset of `bors.some-repo.review`, so this shouldn't
# be set if `review` is also set.
bors.some-repo.try = true

# Access to the dev-desktop program.
# See https://forge.rust-lang.org/infra/docs/dev-desktop.html
dev-desktop = true
```

## Repos

Repos are configured by creating a file in the `repos` folder
under the corresponding org directory. For example, the `rust-lang/rust`
repository is managed by the file "repos/rust-lang/rust.toml".

The following sections describe the options available.[^missing]

If you need to transfer a repository into the `rust-lang/rust` org from outside the org, please consult with the Infrastructure Team. The general process is to get permission from infra to transfer it, and to coordinate transferring the repo (transfer requests expire after 24 hours, so be sure to coordinate accordingly). Then create a PR to the team repo to add the repository to set up permissions.

[^missing]: If particular GitHub settings are not mentioned here, consult with the Infrastructure Team to either have them manually make the changes, or to add support for the missing settings to the sync-team tool.

### General repository settings

```toml
# The org this repo belongs to (required)
org = "rust-lang"
# The name of the repo (required)
name = "my-repo"
# A description of the repo (required)
description = "A repo for awesome things!"
# A URL that is displayed next to the description.
homepage = "https://www.rust-lang.org/"
# The bots that this repo requires (required)
bots = ["bors", "rustbot"]
# Should the repository be private? (optional - default `false`)
# Note that this only serves for documentation purposes, it is
# not synchronized by automation. If you need to create a private
# repository, please consult with the Infrastructure Team.
private-non-synced = false
# Whether to automatically delete head branches after their pull requests
# are merged (optional - default `true`).
# Note that this default differs from GitHub's, which is `false`.
# See https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-the-automatic-deletion-of-branches
delete-branch-on-merge = true
# Determine who can open PRs against this repository.
# The possible values are:
# - "all": Anyone can open PRs (the default)
# - "collaborators": Only collaborators (members of teams specified in the [access.teams] table with at least "write"
#   access) can open PRs.
pr-creation-policy = "all"
```

#### Bots

Here are the available bots that can be added to the `bots` array:

- `datadog`: installs a GitHub App used by DataDog. Used for [CI Visibility](https://www.datadoghq.com/product/ci-cd-monitoring/). It has read access to organization members, and repository
  actions, administration, checks, code scanning alerts, commit statuses, contents,
  deployments, issues, pull requests, secret scanning alerts and secrets.
  It only works on `rust-lang` org repositories. If you need this for other repositories,
  ask in [`#t-infra`](https://rust-lang.zulipchat.com/#narrow/channel/242791-t-infra) on Zulip.
- `renovate`, `forking-renovate`: See the [Renovate Forge docs](https://forge.rust-lang.org/infra/docs/renovate.html).
- TODO: Document other bots.

### GitHub Pages

GitHub Pages settings can optionally be managed from the repo TOML file. If the
`[pages]` section is absent, sync-team tool will not modify the repository's existing
GitHub Pages settings.

```toml
# Build Pages from a branch. `path` is optional and defaults to "/".
[pages]
build-type = "legacy"
branch = "gh-pages"
path = "/docs"
```

```toml
# Build Pages from a GitHub Actions workflow.
[pages]
build-type = "workflow"

[environments.github-pages]
```

For `legacy`, `branch` is required and `path` must be either `/` or `/docs`.
For the `workflow` build type, `branch` and `path` must not be set, and the repository must
define the `github-pages` environment (GitHub automatically creates this
environment for Pages deployments, and sync-team would delete it if it is not
defined in the repo TOML file).

### Repository access

Access to a repository is given on a per-team basis. Teams who are responsible for a repository may give access to other teams at their discretion.

See [GitHub's documentation][github-roles] for information on what each role is allowed to do. The recommendations for choosing a role are:

- `admin` — No users or teams except for org owners should have this permission level.
- `maintain` — Teams may have this permission level at their discretion for repositories the team is responsible for.
- `write` — Teams that are responsible for a repository should have at least this permission level.
- `moderate` — For teams who want to moderate and edit issues, discussions, and manage pull requests.
- `triage` — For teams who want to manage issues, discussions, and pull requests.
  Use `moderate` if the team needs to edit other people's issue descriptions or titles, too.
- `read` — For teams who only need to view or discuss the repository, e.g. to access a private repository.

[github-roles]: https://help.github.com/en/github/setting-up-and-managing-organizations-and-teams/repository-permission-levels-for-an-organization

```toml
# The list of teams with access to this repository (required).
#
# The key is the team name, and the value is either:
# - "read"
# - "triage"
# - "moderate"
# - "write"
# - "maintain"
# - "admin"
#
# Instead of showing the team name, the API contains the names of all the GitHub teams
# in the `[[github]]` list of the team TOML file.
# In other words, the teams are "expanded" to their corresponding GitHub teams.
[access.teams]
compiler = "write"

# Access granted to individuals. DO NOT USE! Access should only be given based
# on teams.
#
# The key is the GitHub username, and the value is the permission level (same as teams).
[access.individuals]
octocat = "write"
```

### Repository rulesets

[Rulesets] restrict actions on specified branches or tags. It is strongly encouraged to set up a ruleset on the default branch (e.g. `main` or `master`).

The behavior of rulesets depends on whether or not `bors` is enabled in the `bots` key mentioned above:

- If bors is not enabled, then the default will be to require at least one approving review (via GitHub's PR UI).
- If bors is enabled, approvals via GitHub's UI is not required (since we count the `@bors r+` comment as an approval). Also, bors will be added to the "allowed pushers".

Admins cannot override these rulesets. If an admin needs to do that, they will need to temporarily edit the repository ruleset in the GitHub settings.

[Rulesets]: https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/about-rulesets

```toml
# The repository rulesets (optional)
[[rulesets]]
# The pattern matching the branches or tags to be protected (required)
pattern = "main"
# Custom name for the GitHub ruleset created from this entry.
# If not specified, defaults to "Ruleset for <pattern>".
# (optional)
name = "My custom ruleset name"
# Which CI checks to are required for merging (optional)
# Cannot be set if `pr-required` is `false`.
#
# For regular GitHub Actions, this is the name of the *job* that is required,
# not the name of the workflow or the workflow filename. The name of the job
# defaults to its YAML key name, or can be overridden with the `name` field.
ci-checks = ["CI"]
# Whether branches must be up to date with the base branch before merging.
# This option is only relevant when `ci-checks` is non-empty.
# This option is also not suggested if you use a merge queue.
# (optional - default `false`)
require-up-to-date-branches = false
# Whether new commits after a reviewer's approval of a PR
# merging into this branch require another review.
# (optional - default `false`)
dismiss-stale-review = false
# Whether all PR conversations must be resolved before merging.
# (optional - default `false`)
require-conversation-resolution = false
# Whether PRs that modify files with a designated code owner require
# an approving review from one of those code owners.
# This only has an effect if the repository has a CODEOWNERS file.
# Cannot be set if `pr-required` is `false`.
# Cannot be set if `bypass-apps` contains "bors".
# (optional - default `false`)
require-code-owner-review = false
# Prevent merge commits from being pushed to matching branches.
# When this option is set, one cannot use `merge` as merging method
# for a Merge Queue. Use squash or rebase instead.
# (optional - default `false`)
require-linear-history = false
# Is a PR required when making changes to this branch?
# (optional - default `true`)
pr-required = true
# How many approvals are required for a PR to be merged.
# This option is only relevant if bors is not used.
# Cannot be set if `pr-required` is `false`.
# (optional - default `1`)
required-approvals = 1
# Which GitHub teams have access to push/merge to this branch.
# If unspecified, all teams/contributors with write or higher access
# can push/merge to the branch.
# Teams mentioned in this array must also have access to the repo
# in [access.teams].
# (optional)
allowed-merge-teams = ["awesome-team"]
# Determines the GitHub Apps that can bypass this ruleset.
# When a bot manages the queue, some other options, like
# `required-approvals` and `pr-required` options are not valid.
#
# Currently supported values: "bors", "workflows-crates-io", "promote-release".
# (optional)
bypass-apps = ["bors"]
# Merge queue configuration for this branch. (optional)
merge-queue = {
  # (optional - default `false`)
  enabled = false,
  # How GitHub merges entries from the queue.
  # Options are "merge", "rebase", or "squash".
  # (optional - default `merge`)
  method = "merge",
  # Limit the number of queued pull requests requesting checks and workflow runs at the same time.
  # (optional - default `5`)
  max-entries-to-build = 5,
  # The time merge queue should wait after the first PR is added to the queue for the minimum group size to be met. After this time has elapsed, the minimum group size will be ignored and a smaller group will be merged.
  # (optional - default `5`)
  min-entries-to-merge-wait-minutes = 5,
  # The maximum number of PRs that will be merged together in a group.
  # (optional - default `5`)
  max-entries-to-merge = 5,
  # Maximum time for a required status check to report a conclusion. After this much time has elapsed, checks that have not reported a conclusion will be assumed to have failed
  # (optional - default `60`)
  check-response-timeout-minutes = 60
}
# Whether to prevent branch creation.
# (optional - default `true`)
prevent-creation = true
# Whether to prevent branch deletion.
# (optional - default `true`)
prevent-deletion = true
# Whether to prevent force pushes to the branch.
# (optional - default `true`)
prevent-force-push = true
# Whether to prevent updates to the branch, such as merging a PR or pushing commits.
# (optional - default `false`)
prevent-update = false
# Whether the protection applies to branches or tags.
# Options are "branch" or "tag".
# (optional - default `branch`)
target = "branch"
```

### Repository environments

GitHub environments are used to configure deployment protection rules and secrets for GitHub Actions workflows. This repository can manage environment names and deployment branch and tag policies for repositories.

```toml
# The environments in this repository (optional)
# Use table-of-tables syntax where the key is the environment name
[environments.production]
# List of branch patterns that can deploy to this environment (optional)
# If empty or omitted, any branch can deploy
branches = ["main", "release/*"]
# List of tag patterns that can deploy to this environment (optional)
tags = ["v*", "release-*"]

[environments.staging]
# Only specific branches can deploy to staging
branches = ["develop", "staging"]
# No tag patterns specified - no tags can deploy

[environments.development]
# No branch or tag patterns specified - any branch or tag can deploy
```

### Repository custom properties

[Repository custom properties] are values set on a repository to add metadata. For example, they are used to opt it into org-wide tooling. The property must first be defined at the organization level by an infrastructure admin.

String, boolean, and string array values are supported.

[Repository custom properties]: https://docs.github.com/en/organizations/managing-organization-settings/managing-custom-properties-for-repositories-in-your-organization

```toml
# Repository custom properties (optional)
[custom-properties]
# Set a property name to a boolean value
example-flag = true
# Or set a text-type property to a string value
status = "active"
# Or set a multi-select property to a list of string values
colors = ["red", "green"]
```

By default, `team` sets the `crabwatch` custom property to `true` for all non-archived repositories in the `rust-lang` organization.
This enables the [Crabwatch](https://github.com/rust-lang/crabwatch) GitHub Action.

If you want to disable Crabwatch in a repository, add it to the `crabwatch-deny-list` in the root `config.toml`.

Properties set on GitHub but not declared here are removed.

### Crates.io crate management

Configure properties of crates.io recorded in the `team` database. Such crates will only be owned by the special
`rust-lang-owner` crate on crates.io. You can also configure Trusted Publishing from the given repository, so that
the crates can be published from CI, and configure teams that will be able to yank/unyank releases of this crate.

```toml
[[crates-io]]
# Crates to which the settings below apply. (required)
crates = ["regex"]
# Name of a GitHub Actions workflow file that will publish the crates (optional)
# Must be present if `publish-environment` is set.
publish-workflow = "ci.yml"
# GitHub Actions environment that has to be used for the publishing (optional)
# Must be present if `publish-workflow` is set.
publish-environment = "deploy"
# Set of GitHub teams that will have yank/unyank access to these crates. (optional, defaults to empty array)
teams = ["awesome-team"]
```

> [!TIP]
> To list the public crates of a workspace, run:
> `cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.publish == null or .publish == true) | .name'`

See also the [forge trusted publishing docs](https://forge.rust-lang.org/infra/docs/trusted-publishing.html).
