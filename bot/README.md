# Hunter Pass keeper

Targets Terra phoenix-1 and a single Hunter Pass contract. Requires Node.js 22+, reviewed deployment configuration, a dedicated low-balance non-admin wallet, and a committed npm lockfile before enabling GitHub Actions. Never commit `.env` or a mnemonic. Production signing is deliberately disabled pending review. The keeper can trigger reward collection, conversion, donation sync, scheduled draw verification, bounded payouts and unstaking; all these calls are permissionless. `hunter-pass-keeper.yml` lives in `.github/workflows/`.
