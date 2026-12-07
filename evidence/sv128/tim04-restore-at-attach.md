# TIM-04 restore-at-attach evidence

- measurement base HEAD: `66877c00f13a9ebd8d23482caa8f32415c8a54a0`; implementation commit: `bbc0d03342e0329cae83dad44a76a5bc676ecbaf`; OS/Arch: Windows/x86_64.
- lanes ran on the implementation working tree before it was committed; the final lint/focused-test/fmt lanes were rerun after the whitespace-only rustfmt synchronization. Broad lane results are valid because the intervening delta was formatting-only.
- fixed-point disclosure: this evidence file itself is committed after measurement, so final PR HEAD advances beyond measurement HEAD by an evidence-only commit.
- restore matrix after B2: exact-quality open/reload/boot=restored; project_new=no_op; missing=skipped(no_candidates); empty registry=unavailable(artifact_unavailable); corrupt blob=failed pre-execution; restore hook failure=failed(restore_state, rollback unavailable); BestEffort applied=degraded/capture_quality_degraded; mixed Unsupported + applied=degraded/partial_restore.
- fmt mirror identity: `/g/sv128tim04fmt`, same HEAD `66877c00`, tracked diff SHA-256 `b49724bd2cf7624f3a98dfb28e29a32901d7408abbbf78655438d9ba8e276d0a`, changed Rust file `git hash-object` values matched source exactly before canonical execution.

## Lane ledger

| lane | exit | verdict | start/end HEAD | output sha256 | note |
|---|---:|---|---|---|---|
| fmt-check | 1 | InfrastructureFailure | 66877c00/66877c00 | 329a4a5c90936bf524fe1f7636aaad866827bcabbfb9ca312c64924eb72ab00c | dispatch path; Windows os error 206 |
| fmt-check | 0 | Pass | 66877c00/66877c00 | d9e30b38ec3f2bb2561f7d67fe2080be9bc7db4e4d6053fb11b0302d36847184 | mirror canonical equivalent |
| check-project | 0 | Pass | 66877c00/66877c00 | 5fa827a124d61f3176f55c569a3407dd0938d2ceef42fa13d90775a4bded7dc6 | local |
| lint-project | 0 | Pass | 66877c00/66877c00 | c6aa527cb9f7da51143598eb2f9d929512de6cf7da71fc4bc10832ec31e0c9dd | local |
| test-project-restore | 0 | Pass | 66877c00/66877c00 | 4a7ae25940326438c4193ad4b8326c99dd221ffeb3a4c55afca8b9600542230c | 5 tests |
| test-project-plugin-state | 0 | Pass | 66877c00/66877c00 | eb401afc3cf640b595df6693fca10809c699ece571b4b75664ed241fd37daea0 | local |
| test-project-full | 0 | Pass | 66877c00/66877c00 | 261e865a9e20e60316ed8d85169a6e22e27afa26fdfc1451d1d3879a7eb2913a | local |
| check-app | 0 | Pass | 66877c00/66877c00 | 2ffeabccc71881068fed949fdadbcc0e72bfb2dc3aefde0416f5397300902fe4 | local |
| lint-app | 0 | Pass | 66877c00/66877c00 | 098cf22483fb810eb22de42017c582eb3ad78c118c9ac301c1effb300e6686f0 | rerun after similar-names correction |
| test-app-restore | 0 | Pass | 66877c00/66877c00 | 8caaa5bf4d7b544680326bcb103e424e504243d6472198cf89ba402f01637089 | final focused oracle; 9 tests |
| test-app-reattach | 0 | Pass | 66877c00/66877c00 | 496646c1d0cde73652b5a92cbc94a27a78ccdb0299c7ecba2571fb8d5843d299 | adjacent regression |
| test-app-save | 0 | Pass | 66877c00/66877c00 | 680a27ace2fff8422e8ae466c81df14ac032383a1cea9c43af44aae6337d29b3 | adjacent regression |
| test-app-full | 0 | Pass | 66877c00/66877c00 | ce421a49fb65cf2da9325f48968d1bfd85c2c27c55ddcfc550c100820427275c | local |
| check-headless-deps | 0 | Pass | 66877c00/66877c00 | 43300f4b506fd23f3bcc0bd5b6f209345d7950b600b524d4e820a6fc97a9b05c | local |

Canonical commands are the `mise run` commands in the task specification. Full logs were transient; digests are SHA-256 of complete captured output. No timeout or inconclusive lane is counted as pass. Gate independently ran `test-rt` at pre-fix head `66877c00` with 193 passed/0 failed; this B2 patch does not modify RT callback/process paths, so that independent result is cited rather than misrepresented as a fresh post-fix local lane.
