# ChatGPT Subscription

Id `openai-subscription`. Signs in through the browser with callback
`http://localhost:1455/auth/callback`; the account id comes from the
token. Turns go to the Codex backend (`responses` wire) at
`chatgpt.com/backend-api/codex`, always with a reasoning effort; tokens are
renewed before they expire and once after a 401. The catalog is
`/codex/models`.

It also connects with an OpenAI API key (`ways` → `api_key`, holder
`service`): the key an administrator creates in the organization's project at
`platform.openai.com` goes as the bearer to the public Responses API at
`platform_api` (`api.openai.com/v1`, `/responses`), without the Codex headers
or the Codex instructions (`bind`); the catalog is `/v1/models` (chat models
only), it is never refreshed and reads no plan usage. In shared mode this is
the only way offered, since the browser sign-in is a person's own ChatGPT
plan.
