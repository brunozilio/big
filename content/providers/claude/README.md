# Claude Subscription

Id `claude-subscription`. Signs in through the browser with callback
`http://localhost:<free port>/callback`. Turns go to the Messages API
(`messages` wire) signed in with the OAuth beta headers and
`subscription_api_version`; when the account's
catalog answers empty, a fixed list of current models is offered.

It also connects with an Anthropic API key (`ways` → `api_key`, holder
`service`): the key an administrator creates in the organization's workspace
at `platform.claude.com` goes as `Authorization: Bearer` with
`anthropic-version` from `api_version` in the `config` export (an optional workspace
ID goes as `anthropic-workspace-id`, for a key not scoped to one), the
OAuth beta headers and the Claude Code identity line are left out (`bind`),
the catalog is the same `/v1/models`, it is never refreshed and reads no plan
usage. In shared mode this is the only way offered, since the browser sign-in
is a person's own subscription.
