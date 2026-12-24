# The team's AI providers (BYOK)

Design, decided 2026-12-24. Today a team either uses wagudesk's AI credit
(OpenRouter, one key per team, a curated list of models) or, set by the
operator, its own OpenRouter key or one OpenAI-compatible endpoint
(`wgd byok <id> set-endpoint`, [Team model and self-hosting](../SELF-HOSTING.md)).
Goal: a team's **admin** configures its AI providers completely from
the team page, with a guided interface, when the superadmin allowed it.

## Decisions

| Question | Decision |
|---|---|
| Who allows it | the **superadmin**, per team: « BYOK autorisé » in « Réglages de l'équipe » (`customer.toml` `[llm] byok = true`). Without it the section is absent and only wagudesk's credit is used |
| Who configures | the team's **admins**, on the team page (wgd-auth), through wgd-cp |
| Providers | presets: OpenRouter, OpenAI, Anthropic (native Messages API), Google Gemini, Mistral, Infomaniak AI, Groq, mammouth.ai, Azure OpenAI, AWS Bedrock (its OpenAI-compatible endpoint with a Bedrock API key); and a free **OpenAI-compatible** server (vLLM, LiteLLM, Ollama, llama.cpp…) |
| Several at once | yes: the team registers providers; each **usage** points to one provider and one model |
| Usages | **chat** (the main model, required), **images** (vision), **dictation** (audio), **tasks** (the list a scheduled task or sub-agent may choose from), **fallback** (when the main one fails) |
| Model choice | from the provider's own list (`/models`), with capabilities checked before saving: tool calls (required for chat and tasks), images, audio |
| Keys | write-only: checked, kept in wgd-cp's vault, never shown again nor sent to the browser; the agent gets them through `secrets.env` only |
| Credit | as soon as the chat usage is on a team provider, wagudesk's credit is off for that team (no packs, no gauge; « IA » shows the provider) — as BYOK today |
| Back to wagudesk | one button, for the admin: the team's providers kept but unused; the curated models and the credit again |

## What the admin sees

```mermaid
flowchart LR
  A["« Modèles IA » (team page)"] --> B["Ajouter un fournisseur"]
  B --> C{"Preset or<br/>OpenAI-compatible"}
  C --> D["Key (+ URL, region,<br/>deployment when needed)"]
  D --> E["Tester: models listed,<br/>a tool call, an image"]
  E -->|ok| F["Saved (key never shown again)"]
  E -->|fails| D
  F --> G["Usages: chat · images ·<br/>dictation · tasks · fallback"]
  G --> H["Pick a model per usage<br/>(capability badges)"]
  H --> I["Enregistrer: agent<br/>restarted, in use"]
```

- A list of the team's providers: name, kind, host, state of the last
  test, which usages use it; « Tester », « Changer la clé »,
  « Retirer » (refused while a usage points to it).
- A usages table: for each usage, the provider and model, with badges
  (outils, images, audio) and a warning when a capability is missing
  (e.g. no vision model: images are not read).
- Plain-French errors from the test: wrong key, model not listed, no
  tool calls, unreachable, plain `http://` to a public address refused.

## Configuration

In the team's workspace, `customer.toml` (commits by wgd-cp, author = the
admin), never a key:

```toml
[llm]
byok = true                      # set by the superadmin

[[llm.providers]]
id = "mistral"                   # the team's name for it
kind = "mistral"                 # preset, or "openai-compatible"
# url = "https://…/v1"           # openai-compatible, azure (resource), bedrock (region)
# region = "eu-central-1"        # bedrock
# api_version = "…"              # azure, when needed

[[llm.providers]]
id = "local"
kind = "openai-compatible"
url = "http://10.8.0.5:11434/v1"

[llm.usage]
chat = "mistral:mistral-large-latest"
images = "mistral:pixtral-large-latest"
dictation = ""                   # empty: dictation off
tasks = ["mistral:mistral-small-latest", "local:qwen3:14b"]
fallback = "local:qwen3:14b"
```

Keys: wgd-cp's vault, `<id>/llm/<provider id>`.

## The contract between wgd-cp and the agent

What wgd-cp gives the stack when the team uses its providers (`[llm]
byok = true` and `[llm.usage] chat` set); empty otherwise (wagudesk's
credit, as today):

| Variable | Where | Content |
|---|---|---|
| `AGENT_LLM_PROVIDERS` | customer.env | JSON list, no key: `[{"id": "mistral", "kind": "mistral", "url": "https://api.mistral.ai/v1", "region": null, "api_version": null}]` (`url` always filled, from the preset when not set) |
| `AGENT_LLM_USAGE` | customer.env | JSON: `{"chat": "mistral:mistral-large-latest", "images": "…", "dictation": "", "tasks": ["…"], "fallback": "…"}` |
| `LLM_KEY_<ID>` | secrets.env (0600) | one per provider; `<ID>` = the provider id upper-cased, every character outside `A-Z0-9` replaced by `_` |
| `VISION_PROVIDER` | customer.env, for mcp-site | JSON of the images usage's provider plus `model` (empty: `VISION_MODEL` as today); its key as `VISION_API_KEY` in secrets.env |

Kinds and their protocol: `openrouter`, `openai`, `mistral`, `infomaniak`,
`groq`, `mammouth`, `gemini` (OpenAI-compatible endpoint), `bedrock`
(OpenAI-compatible endpoint, region in the URL), `openai-compatible`:
OpenAI chat completions; `anthropic`: Anthropic Messages; `azure`: Azure
OpenAI (header `api-key`, resource URL, `api_version`).

### How the agent reads it

`agent/src/providers.rs` (lot 2):

- **Read once at start**, keys included (`LLM_KEY_<ID>`; empty: no auth
  header, a local server). Set but unreadable, or `chat` on a provider not
  registered or of an unknown kind: the agent does not start (nothing goes
  to wagudesk's credit instead). `LLM_*`, `LLM_PARAMS`, `LLM_VISION`,
  `AGENT_LLM_MODELS`, `AGENT_LLM_FALLBACK` are then unused.
- **Clients** (oi-kit-providers): `anthropic` → `AnthropicProvider`
  (`x-api-key`, `anthropic-version`; `url` with or without `/v1`);
  `openrouter` → `OpenRouterProvider`; the other OpenAI-protocol kinds
  (`openai`, `mistral`, `infomaniak`, `groq`, `mammouth`, `gemini`,
  `bedrock`, `openai-compatible`) → `OpenAiCompatibleProvider` (Bearer,
  `url` + `chat/completions`); `azure` → `OpenAiCompatibleProvider` with
  header `api-key`: with `api_version`,
  `<resource>/openai/deployments/<model>/chat/completions?api-version=…`
  (the usage's model is the deployment name), without, Azure's v1 API
  `<resource>/openai/v1/chat/completions`. Default choice, to confirm:
  not oi-kit's `azure_foundry` (it discovers Foundry deployments and picks
  Responses or Messages by itself) nor `google` (the preset uses Gemini's
  OpenAI-compatible endpoint).
- **Routing**: a conversation → `chat`; a scheduled task's `model:` and
  `task_start`'s `model` → one of `tasks`, named `provider:model` exactly
  (split at the first `:`, so `local:qwen3:14b` works), on that
  provider's client; `fallback` → any registered `provider:model`, tried
  once on a passing failure as before (models.rs), even when it is the
  same model on another provider; dictation → `dictation` through an
  OpenAI chat completion with `input_audio` (empty, or an `anthropic`
  provider: dictation off, `me.voice` false, even with the module on).
- **Images**: the chat model is given images itself only when `images`
  is the chat usage (same provider and model). Otherwise images are files
  read by mcp-site's `image_read`, which calls `VISION_PROVIDER`
  (OpenAI chat completions with a data URL; Anthropic Messages with a
  base64 image block; Azure with `api-key`) with `VISION_API_KEY`.
  `images` empty: `me.images` false (the page offers none). wgd-cp
  should then leave `VISION_PROVIDER` empty and set `VISION_MODEL=none`,
  so `image_read` sends nothing anywhere.
- **Costs**: none counted (tokens only), as `LLM_OWN`.
- **`me.llm`**: `{host, own: true, team: true, provider, kind, model}`
  (the chat usage); the sidebar's « IA » shows « <provider name> · <model> ».
- **Keys**: never logged nor in `me`; a provider error that echoes the key
  is masked (`••••`) before it reaches a log, the thread or the model;
  same in mcp-site's `image_read` errors.

## Lots

1. **wgd-cp and the configuration**: `[llm] byok`, `[[llm.providers]]`,
   `[llm.usage]` parsed and checked; the presets table (kind → protocol,
   base URL template, auth header, how to list models, known
   capabilities); the checks of `endpoint_check.rs` generalised per kind
   (list models, a tool call, an image, audio for dictation); the API for
   the team page (list presets, add/replace/remove a provider with its
   key, list a provider's models through the server with the stored key,
   test, save usages, back to wagudesk), each action committed and
   recorded in the team's history; the superadmin toggle; the agent's
   environment (`AGENT_LLM_PROVIDERS` without keys, keys in
   `secrets.env`), wgd-llm told (credit off) as BYOK today; `wgd byok`
   CLI kept working (it writes the same configuration).
2. **wgd-agent**: one provider client per registered provider (oi-kit:
   `openrouter`, `openai`, `openai_compatible`, `anthropic`, `google`,
   `azure_foundry`, Bedrock through `openai_compatible`), the usages
   routed (chat, tasks list, fallback, dictation in `voice.rs`), images
   through the vision usage (`image_read` in mcp-site calls the vision
   provider: OpenAI-compatible or Anthropic formats); `GET /api/v1/me`
   and the sidebar's « IA » show the chat provider.
   **Done (2026-12-24)**: `agent/src/providers.rs`, models.rs, voice.rs,
   mcp-site `vision.rs`, the « IA » label; see « How the agent reads it »
   above. Left: oi-kit's `google` (native Gemini) and `azure_foundry`
   unused (see there); nothing for the operator.
3. **The pages**: the team page's « Modèles IA » section (above), the
   superadmin's « BYOK autorisé » toggle, all in French, at 390 px too.

## Safety

- Keys never reach the browser after they are typed, never the model's
  context, a log or a tool's answer; the model list and tests run on the
  server with the stored key.
- Plain `http://` only to private addresses (as `set-endpoint` today).
- A provider is tested before it can be used; a usage that needs tool
  calls refuses a model without them.
- Every change is a commit with its author and a line in the team's
  history; removing BYOK (superadmin) puts the team back on wagudesk's
  credit at once.
