# Findings 05a: speed, current numbers and done work

Part A of the older 05 file (open minors) is not here; `findings/06-minors.md` replaces it.

## Current numbers

- The newest green main run is 51721934667: 326 s wall, with macOS test shards at 299, 195 and 163 s. (C-021)

- The CI job caps `target/` at 30 GB and wipes it when larger. **Evidence:** `.github/workflows/ci.yml:L59`
> if [ "${size:-0}" -gt 31457280 ]; then echo "target/ is over the cap: wiping"; rm -rf target; fi

- The dev and test profiles use line tables only for debug info. **Evidence:** `Cargo.toml:L27-28`
> [profile.dev]
> debug = "line-tables-only"

## Done

- macOS tests run in three nextest shards on ready pull requests. (C-018)

- The Windows clean step keeps `target/`. **Evidence:** `.github/workflows/ci.yml:L54`
> git clean -ffdxq -e target/

## Unverified

Rebuild and token figures are from the notes, not checked here: clean build 369 s before and 239 s after line tables, incremental 12.5 s median, 1.82 M weighted tokens per sub-phase (median of 40), and RTK covering 26 percent of 43,900 commands.

Is `spike/target` capped? The spike workflow was not found to have a size cap; `ci.yml` caps only `target/`.

Are the older runs 51720887409 (green), 51708893305 and 51702320045 (failed) as the notes say? Not checked.
