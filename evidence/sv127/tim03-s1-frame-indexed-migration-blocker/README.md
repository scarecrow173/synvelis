# TIM-03 S1 frame-indexed consumer migration blocker evidence

Date: 2026-12-07  
Synvelis head: `a8eebb61c73b899896d2e22eb889beff9e5d316f`  
Base at branch creation: `02cb2f4008805346d4eaf75fe4d798dcdbc86c7d`  
Ruviform revision: `073c0624bd9f957b9c26e7fb5e74b27a06cdd99c`

## Verdict

**Blocked / NotAccepted.** The production L1 composition route is observably attached with `l1.frame_indexed_pcm.v1`, but the migrated TIM-03 S1 exactness oracle still observes the old tiny-edge quantization on both real ABIs. This is not treated as a Pass and no consumer-side requantization or click correction was added.

## Positive wiring evidence

A temporary diagnostic print in `connect_attached` (removed after the run) reported, for the production-composition L1 processors used by the VST3 lane:

```text
tim03-debug attach frame_indexed=true contract=FrameIndexedPcmV1
```

Raw log: `vst3-attach-contract-diagnostic.log`.

Therefore the hard-coded `consumer_wiring` row metadata is corroborated for this reproduction: the failure is not explained by the production lane silently remaining on `AttachOptions::legacy()`.

## Physical split evidence

For `vst3/W100/B1`, the same diagnostic run reported exact physical process lengths around the boundary:

```text
start=300 frames=1
start=301 frames=99
```

with surrounding ordinary 100-frame calls. Thus the bridge scheduler did not collapse the `1+99` physical partition. Nevertheless the observed click frame was `[776]` while the independent exact law requires `[777]`.

For `vst3/W99`-style tiny-edge geometry (`W100/B99` in the reordered diagnostic), the physical partition was `99+1`, while the observed click frame was `[876]` against the exact expectation `[875]` — the old next-window-head quantization.

## Real ABI reproduction

Commands used the double-separator cargo form required by the current mise lane implementation:

```sh
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- -- --ignored --test-threads=1 --nocapture vst3_arbitrary_interior_scheduling
mise run test synvelis-app --test tim03_l1_arbitrary_interior_scheduling -- -- --ignored --test-threads=1 --nocapture clap_arbitrary_interior_scheduling
```

Observed failures:

- VST3 `W100/B1`: observed `[776]`, expected `[777]` (`vst3-attach-contract-diagnostic.log`).
- CLAP `W100/B1`: observed `[776]`, expected `[777]` (`clap-matrix-blocker.log`).

The ABI-independent identical failure rules out a VST3-only fixture/adapter artifact.

## Why this is an upstream integration blocker

Ruviform `073c0624` explicitly scopes its impl-s5 production real ABI oracle as evidence input only; its spec and PR state that consumer migration readiness, RuntimeVerified attestation issuance, deterministic hardening, formal verification, and offline-render oracle remain later gates. The upstream oracle validates frame-indexed PCM placement with static transport/repeated physical shapes. It does not exercise Synvelis's atomic `Stop+Seek+Play` scheduled at an arbitrary interior boundary.

The Synvelis reproduction isolates the remaining mismatch more narrowly:

1. frame-indexed attach is active;
2. exact `1+99` / `99+1` physical process partitions occur;
3. scheduled receipt correlation is not the first failing assertion;
4. the audible result still matches the legacy head/next-head quantization.

That combination means the consumer migration cannot honestly be accepted against `073c0624`. The responsible invariant is upstream of the Synvelis host-adapter opt-in: either the frame-indexed stream/copy integration or the scheduled transport position integration does not preserve interior transport timing for isolated tiny-edge partitions. Synvelis must not mask it by shifting clicks, requantizing boundaries, or restoring the deleted `Unsupported` exception.

## Validation that did pass

`cargo check --locked --all-targets -p synvelis-app` passed at the pre-merge head; raw output is in `cargo-check-synvelis-app.log`.

## Required unblock condition

Before this branch can be accepted, Ruviform needs a consumer-migration-oriented oracle/fix covering dynamic interior scheduled transport (`Stop+Seek+Play` in one atomic group) through the production L1 frame-indexed path, and this lane must pass VST3/CLAP with the independent click law and exact physical process lengths. The full Synvelis lane ledger/evidence chain must then be regenerated at the merged head.
