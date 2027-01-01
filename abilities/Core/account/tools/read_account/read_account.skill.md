# read_account

## Usage

- Reads only the account of the person you are talking to; nobody else's, also for an administrator.
- `plan` answers `plan` (tier, name, `until`: Unix seconds, null for no end) and `billing`. Read amounts only from `billing.summary`; when `billing` or `summary` is null, say that no balance is shown here.
- `usage` adds up the days asked for, the largest row first. `own_costs_only: true` means the cost of the app's own models is left out: say so instead of calling them free.
- `agents` gives each agent's `short_name`, which `list_models` and `change_model` take. Two agents may have the same name: tell them apart by short name and description.
- `sign_ins` and `connections` give the `id` that `end_account_access` takes. Times are Unix seconds: show them in the person's time zone.
