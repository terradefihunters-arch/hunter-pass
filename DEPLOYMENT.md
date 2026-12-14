# Final deployment policy — validator manager only

This is a deployment checklist, not a release approval. Mainnet contract and keeper gates remain disabled. Never fund the current experimental VDF build.

## Immutable authority model
- The internal `get_config.admin` is a fixed validator-manager account, not the CosmWasm migration admin. Its only privileged execute message is `update_validator { new_validator }`.
- It moves actual eligible bonded principal through the chain's staking Redelegate operation, not to an account. Existing liabilities are preserved; 21-day cooldown and active validator verification apply. The present contract uses one validator; a multi-validator allocation is not implemented.
- No owner-level jackpot withdrawal, principal withdrawal, arbitrary message execution, parameter update, NFT seizure, forced burn, or random-seed override exists. Public operations still have their normal permissions. Validator choice can change slashing and rewards; redelegation is not a guarantee against loss.
- The migration entry point always rejects. Production requires no chain-level migration admin at all. The production instantiate response calls a self-only verification message atomically after wasmd has stored the contract metadata; all production execute calls also require no chain admin.
- The admin website has exactly one signing operation: redelegation. It displays migration status read-only and will not sign unless the reviewed code ID/checksum match and chain admin is absent.

## Review before any irreversible deployment
1. Resolve the authenticated target block hash, unbiased target selection, exact-height capture/keeper liveness and selective-abort issues. The current target timestamp is development-only and not a secure randomness seed.
2. Review the VDF mathematics and long-delay parameter; measure full proof generation and Terra WASM verification gas. Verify all tests, including real chain integration and exit liveness.
3. Confirm final staking design, economic terms, external Eris dependency, fee recipient, manager address, code and keeper version. No changes to money or permissions without explicit approval and review.
4. Record the final source commit and optimized WASM SHA256. Philip must deploy the reviewed, tested artifact, not an old ZIP.
5. Use a fresh production instance with no initial funds and the chain's `--no-admin` option (or equivalent no-admin instantiate message). Set internal `admin` explicitly to the approved validator-manager address. The production gates must only be enabled in the reviewed final source.
6. Verify on-chain contract info has no admin, verify code ID/checksum and internal manager, check actual staking and reward paths with small controlled tests only after review. Publish the deployment identifiers. Configure website and keeper to that exact reviewed version and address.
7. Do not add a generic migration key, arbitrary upgrade mechanism, or hidden recovery transfer. Once deployed without a chain admin, code changes on GitHub do not change that contract. Chain-level consensus upgrades and external dependencies remain separate risks.

No chain transaction has been submitted as part of these source changes.
