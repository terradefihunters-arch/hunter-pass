# Hunter Pass bot

Node.js 22+. Run `npm install`, copy `.env.example` to `.env` locally, fill verified RPC, deployed contract address, chain ID, gas price (uluna) and a dedicated low-balance non-admin wallet mnemonic. Never commit `.env`. Run `npm start`. Use one instance under a service supervisor on a VPS. Test on testnet first. The bot only submits start_draw, resolve_draw and process_due_unstakes. Manual calls remain available. Redemption discovery scans up to 50 token IDs per cycle; large historical collections may delay discovery. No production integration test has been performed.
