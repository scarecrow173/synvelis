// Issue #659 Recovery/ordering explicit-state model checker.
//
// This is an ordering model, not a substitute for the byte-level journal
// codec proofs. It exhaustively explores a bounded abstraction of the
// recording checkpoint/recovery protocol and the recording commit
// idempotency protocol. The negative controls deliberately break the
// modeled protocol and must be detected; they are oracle sensitivity
// controls, not product mutations.
//
// Invoked via `mise run test-formal-recovery-model`.

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { performance } from "node:perf_hooks";

const LANE = "test-formal-recovery-model";
const MODEL_VERSION = 1;
const MAX_CHUNKS = 2;
const MAX_COMMIT_ATTEMPTS = 2;

function clone(value) {
  return JSON.parse(JSON.stringify(value));
}

function stable(value) {
  if (Array.isArray(value)) {
    return value.map(stable);
  }
  if (value && typeof value === "object") {
    return Object.fromEntries(
      Object.keys(value)
        .sort()
        .filter((key) => value[key] !== undefined)
        .map((key) => [key, stable(value[key])]),
    );
  }
  return value;
}

function keyOf(state) {
  return JSON.stringify(stable(state));
}

function rssBytes() {
  return process.memoryUsage().rss;
}

function traceFor(nodes, key) {
  const trace = [];
  let cursor = key;
  let guard = 0;
  while (cursor && guard < 10_000) {
    const node = nodes.get(cursor);
    if (!node) break;
    if (node.action) {
      trace.unshift({ depth: node.state.depth, action: node.action });
    }
    cursor = node.parent;
    guard += 1;
  }
  return trace.slice(-40);
}

function explore(name, initial, expand, check) {
  const started = performance.now();
  let maxRss = rssBytes();
  const initialKey = keyOf(initial);
  const nodes = new Map([
    [initialKey, { state: initial, action: null, parent: null }],
  ]);
  const queue = [initialKey];
  let transitions = 0;

  while (queue.length > 0) {
    const key = queue.shift();
    const node = nodes.get(key);
    const violation = check(node.state);
    if (violation) {
      return {
        model: name,
        verdict: "fail",
        violation,
        trace: traceFor(nodes, key),
        final_state: node.state,
        states_explored: nodes.size,
        transitions_explored: transitions,
        elapsed_seconds: (performance.now() - started) / 1000,
        max_sampled_rss_bytes: Math.max(maxRss, rssBytes()),
      };
    }
    for (const edge of expand(node.state)) {
      transitions += 1;
      const nextKey = keyOf(edge.state);
      if (!nodes.has(nextKey)) {
        nodes.set(nextKey, {
          state: edge.state,
          action: edge.action,
          parent: key,
        });
        queue.push(nextKey);
      }
    }
    if (nodes.size % 512 === 0) {
      maxRss = Math.max(maxRss, rssBytes());
    }
  }

  return {
    model: name,
    verdict: "pass",
    states_explored: nodes.size,
    transitions_explored: transitions,
    elapsed_seconds: (performance.now() - started) / 1000,
    max_sampled_rss_bytes: Math.max(maxRss, rssBytes()),
  };
}

function emit(out, state, action, mutate) {
  const next = clone(state);
  mutate(next);
  next.depth += 1;
  out.push({ action, state: next });
}

// ---------------------------------------------------------------------
// Model R: recording media/journal checkpoint and recovery ordering
// ---------------------------------------------------------------------

function initialRecording() {
  return {
    depth: 0,
    phase: "active",
    crashed: false,
    scanned: false,
    session: "Created",
    sessionEvents: [],
    mediaWritten: 0,
    mediaDurable: 0,
    pendingChunk: false,
    journal: [],
    journalDurableLen: 0,
    nextSeq: 0,
    durableFrontier: null,
    preCrashFrontier: null,
    scanFrontier: null,
    finalized: false,
    finalizedChunks: null,
    finalOutcome: null,
    resumed: false,
  };
}

function legalSessionTransition(from, to) {
  return (
    (from === "Created" && to === "Open") ||
    (from === "Open" && to === "Closed") ||
    (from === "Closed" && to === "Finalized")
  );
}

function countChunkRecords(journal) {
  return journal.filter((record) => record.kind === "chunk").length;
}

function lastSeq(journal) {
  return journal.reduce((last, record) => Math.max(last, record.seq), -1);
}

function computeRecordingFrontier(journal, mediaLen) {
  let chunkRecords = 0;
  let best = null;
  for (const record of journal) {
    if (record.kind === "chunk") {
      chunkRecords += 1;
      continue;
    }
    if (
      record.kind === "checkpoint" &&
      record.mediaDurableAtAppend >= record.chunks &&
      chunkRecords >= record.chunks &&
      mediaLen >= record.chunks
    ) {
      best = { seq: record.seq, chunks: record.chunks };
    }
  }
  return best;
}

function frontierFromDurablePrefix(state) {
  return computeRecordingFrontier(
    state.journal.slice(0, state.journalDurableLen),
    state.mediaDurable,
  );
}

function expandRecording(state, mutation = null) {
  const out = [];
  if (state.phase === "active" && !state.finalized) {
    if (state.session === "Created") {
      emit(out, state, "session/open", (next) => {
        next.sessionEvents.push(["Created", "Open"]);
        next.session = "Open";
      });
    }

    if (
      state.session === "Open" &&
      !state.pendingChunk &&
      state.mediaWritten < MAX_CHUNKS
    ) {
      emit(out, state, "media/write-chunk", (next) => {
        next.mediaWritten += 1;
        next.pendingChunk = true;
      });
    }

    if (state.pendingChunk) {
      emit(out, state, "journal/append-chunk", (next) => {
        next.journal.push({
          kind: "chunk",
          seq: next.nextSeq,
          chunks: next.mediaWritten,
        });
        next.nextSeq += 1;
        next.pendingChunk = false;
      });
    }

    if (state.mediaDurable < state.mediaWritten) {
      emit(out, state, "media/sync", (next) => {
        next.mediaDurable = next.mediaWritten;
      });
    }

    const chunkCount = countChunkRecords(state.journal);
    const lastCheckpointChunks = state.journal
      .filter((record) => record.kind === "checkpoint")
      .reduce((last, record) => Math.max(last, record.chunks), 0);
    if (
      (state.session === "Open" || state.session === "Closed") &&
      !state.pendingChunk &&
      chunkCount > lastCheckpointChunks
    ) {
      const mayCheckpoint =
        mutation === "checkpoint-without-media-sync" ||
        state.mediaDurable >= chunkCount;
      if (mayCheckpoint) {
        emit(out, state, "journal/append-checkpoint", (next) => {
          next.journal.push({
            kind: "checkpoint",
            seq: next.nextSeq,
            chunks: chunkCount,
            mediaDurableAtAppend: next.mediaDurable,
          });
          next.nextSeq += 1;
        });
      }
    }

    if (state.journalDurableLen < state.journal.length) {
      emit(out, state, "journal/sync", (next) => {
        next.journalDurableLen = next.journal.length;
        next.durableFrontier = frontierFromDurablePrefix(next);
      });
    }

    if (state.session === "Open" && !state.pendingChunk) {
      emit(out, state, "session/close", (next) => {
        next.sessionEvents.push(["Open", "Closed"]);
        next.session = "Closed";
      });
    }

    const canFinalize =
      state.durableFrontier !== null &&
      (mutation === "finalize-illegal-session" ||
        (state.session === "Closed" &&
          countChunkRecords(state.journal) === state.durableFrontier.chunks));
    if (canFinalize) {
      emit(out, state, "finalize/publish-ref", (next) => {
        if (mutation === "finalize-illegal-session" && state.session !== "Closed") {
          next.sessionEvents.push([state.session, "Finalized"]);
        } else {
          next.sessionEvents.push(["Closed", "Finalized"]);
        }
        next.session = "Finalized";
        next.finalized = true;
        next.finalizedChunks = next.durableFrontier.chunks;
        next.finalOutcome =
          next.mediaWritten === next.durableFrontier.chunks &&
          countChunkRecords(next.journal) === next.durableFrontier.chunks
            ? "Complete"
            : "Partial";
      });
    }

    if (!state.crashed) {
      for (
        let mediaSurviving = state.mediaDurable;
        mediaSurviving <= state.mediaWritten;
        mediaSurviving += 1
      ) {
        for (
          let journalSurviving = state.journalDurableLen;
          journalSurviving <= state.journal.length;
          journalSurviving += 1
        ) {
          emit(
            out,
            state,
            `crash/lose-media-to-${mediaSurviving}-journal-to-${journalSurviving}`,
            (next) => {
              next.crashed = true;
              next.phase = "crashed";
              next.pendingChunk = false;
              next.preCrashFrontier = next.durableFrontier;
              next.mediaWritten = mediaSurviving;
              next.mediaDurable = Math.min(next.mediaDurable, mediaSurviving);
              next.journal = next.journal.slice(0, journalSurviving);
              next.journalDurableLen = Math.min(
                next.journalDurableLen,
                journalSurviving,
              );
              next.durableFrontier = null;
            },
          );
        }
      }
    }
  }

  if (state.phase === "crashed") {
    emit(out, state, "recovery/scan", (next) => {
      next.phase = "scanned";
      next.scanned = true;
      const scanJournal =
        mutation === "scan-drops-guaranteed-prefix"
          ? next.journal.slice(0, Math.max(0, next.journalDurableLen - 1))
          : next.journal;
      next.scanFrontier = computeRecordingFrontier(scanJournal, next.mediaWritten);
      next.durableFrontier = next.scanFrontier;
      next.nextSeq =
        mutation === "resume-reset-seq" ? 0 : lastSeq(next.journal) + 1;
    });
  }

  if (state.phase === "scanned" && !state.finalized) {
    if (state.scanFrontier && state.scanFrontier.chunks > 0) {
      emit(out, state, "recovery/finalize", (next) => {
        next.finalized = true;
        next.finalizedChunks = next.scanFrontier.chunks;
        next.finalOutcome =
          next.mediaWritten === next.scanFrontier.chunks &&
          countChunkRecords(next.journal) === next.scanFrontier.chunks
            ? "Complete"
            : "Partial";
      });
    }
    if (!state.resumed) {
      emit(out, state, "recovery/resume-append", (next) => {
        next.journal.push({
          kind: "chunk",
          seq: next.nextSeq,
          chunks: countChunkRecords(next.journal) + 1,
        });
        next.nextSeq += 1;
        next.resumed = true;
      });
    }
  }
  return out;
}

function checkRecording(state) {
  for (const [from, to] of state.sessionEvents) {
    if (!legalSessionTransition(from, to)) {
      return {
        property: "ROP-5",
        message: `illegal session transition ${from} -> ${to}`,
      };
    }
  }

  const seenSeqs = new Set();
  for (const record of state.journal) {
    if (seenSeqs.has(record.seq)) {
      return {
        property: "ROP-6",
        message: `resumed journal sequence ${record.seq} collides with the existing prefix`,
      };
    }
    seenSeqs.add(record.seq);
    if (
      record.kind === "checkpoint" &&
      record.mediaDurableAtAppend < record.chunks
    ) {
      return {
        property: "ROP-1",
        message: "checkpoint entered the journal before its dependent media was synced",
      };
    }
  }

  if (state.journalDurableLen > state.journal.length) {
    return {
      property: "ROP-2",
      message: "durable journal prefix exceeds the surviving journal",
    };
  }
  if (state.mediaDurable > state.mediaWritten) {
    return {
      property: "ROP-2",
      message: "durable media prefix exceeds the surviving media",
    };
  }

  if (
    state.scanned &&
    state.preCrashFrontier &&
    (!state.scanFrontier ||
      state.scanFrontier.chunks < state.preCrashFrontier.chunks)
  ) {
    return {
      property: "ROP-2",
      message: "recovery regressed a checkpoint that journal sync had made durable",
    };
  }

  if (state.scanFrontier) {
    const valid = computeRecordingFrontier(state.journal, state.mediaWritten);
    if (
      !valid ||
      valid.chunks < state.scanFrontier.chunks ||
      state.scanFrontier.chunks > state.mediaWritten
    ) {
      return {
        property: "ROP-3",
        message: "recovery frontier is not justified by the intact replay prefix",
      };
    }
  }

  if (state.finalized) {
    const frontier = state.scanFrontier ?? state.durableFrontier;
    if (
      !frontier ||
      state.finalizedChunks !== frontier.chunks ||
      state.finalizedChunks > state.mediaWritten
    ) {
      return {
        property: "ROP-3",
        message: "finalized source uses bytes outside the verified checkpoint frontier",
      };
    }
    if (
      state.finalOutcome === "Complete" &&
      (state.mediaWritten !== state.finalizedChunks ||
        countChunkRecords(state.journal) !== state.finalizedChunks)
    ) {
      return {
        property: "ROP-3",
        message: "Complete outcome was published despite a validated or unverified tail",
      };
    }
  }
  return null;
}

// ---------------------------------------------------------------------
// Model C: recording commit manifest/registry/marker ordering
// ---------------------------------------------------------------------

function initialCommit() {
  return {
    depth: 0,
    phase: "active",
    stage: "idle",
    attempts: 0,
    crashUsed: false,
    manifest: false,
    manifestDurable: false,
    marker: null,
    markerDurable: false,
    dirDirty: false,
    liveRegistry: false,
    savedRegistry: false,
    liveCommitCount: 0,
    savedCommitCount: 0,
    liveRevision: 0,
    savedRevision: 0,
    applyExecutions: 0,
    doubleApplyObserved: false,
    outcome: null,
    receipt: null,
    successReported: false,
    successLegitimate: false,
    reconciled: false,
  };
}

function expandCommit(state, mutation = null) {
  const out = [];
  const active = state.phase === "active" || state.phase === "recovered";

  if (active && state.stage === "idle" && state.attempts < MAX_COMMIT_ATTEMPTS) {
    emit(out, state, "commit/begin", (next) => {
      next.attempts += 1;
      next.stage = next.manifest ? "manifest-published" : "preparing";
    });
  }

  if (active && state.stage === "preparing") {
    emit(out, state, "commit/publish-manifest", (next) => {
      next.manifest = true;
      next.manifestDurable = false;
      next.dirDirty = true;
      next.stage = "manifest-published";
    });
  }

  if (active && state.dirDirty) {
    emit(out, state, "commit/sync-dir", (next) => {
      if (next.manifest) next.manifestDurable = true;
      if (next.marker) next.markerDurable = true;
      next.dirDirty = false;
      if (next.reconciled && next.liveRegistry && next.marker) {
        next.receipt = "CommittedConfirmed";
      }
    });
  }

  if (active && state.stage === "manifest-published") {
    emit(out, state, "commit/apply-project", (next) => {
      const ignoreRegistry = mutation === "retry-ignores-registry";
      if (next.liveRegistry && !ignoreRegistry) {
        next.outcome = "already-applied";
      } else {
        if (next.liveRegistry) next.doubleApplyObserved = true;
        next.liveCommitCount += 1;
        next.liveRegistry = mutation !== "apply-without-registry";
        next.liveRevision += 1;
        next.applyExecutions += 1;
        next.outcome = "applied";
      }
      next.stage = "applied";
    });
  }

  if (active && state.stage === "applied") {
    emit(out, state, "commit/publish-marker", (next) => {
      next.marker = next.outcome;
      next.markerDurable = false;
      next.dirDirty = true;
      next.stage = "marked";
    });
  }

  if (active && state.liveRevision !== state.savedRevision) {
    emit(out, state, "project/save", (next) => {
      next.savedRevision = next.liveRevision;
      next.savedRegistry = next.liveRegistry;
      next.savedCommitCount = next.liveCommitCount;
    });
  }

  const successAllowed = state.markerDurable && state.liveRegistry;
  if (active && state.stage === "marked" && state.marker && successAllowed) {
    emit(out, state, "commit/report-success", (next) => {
      next.successReported = true;
      next.successLegitimate = next.markerDurable && next.liveRegistry;
      if (next.successLegitimate && next.liveRegistry && next.marker) {
        next.receipt = "CommittedConfirmed";
      }
      next.stage = "settled";
    });
  }

  if (state.phase === "recovered" && state.receipt === "PublishIndeterminate" && !state.reconciled) {
    emit(out, state, "commit/reconcile-marker", (next) => {
      next.marker = "already-applied";
      next.markerDurable = false;
      next.dirDirty = true;
      next.reconciled = true;
      next.stage = "idle";
    });
  }

  if (
    state.phase === "recovered" &&
    (state.stage === "recovered" || state.stage === "idle") &&
    state.attempts < MAX_COMMIT_ATTEMPTS
  ) {
    emit(out, state, "commit/retry-begin", (next) => {
      next.attempts += 1;
      next.stage = next.manifest ? "manifest-published" : "preparing";
      next.phase = "recovered";
      next.receipt = null;
    });
  }

  if (!state.crashUsed && state.phase !== "crashed") {
    const manifestOptions = state.manifestDurable ? [true] : [true, false];
    const markerOptions = state.markerDurable ? [true] : [true, false];
    for (const manifestSurvives of manifestOptions) {
      for (const markerSurvives of markerOptions) {
        emit(
          out,
          state,
          `crash/manifest-${manifestSurvives ? "kept" : "lost"}-marker-${markerSurvives ? "kept" : "lost"}`,
          (next) => {
            next.crashUsed = true;
            next.phase = "crashed";
            next.stage = "crashed";
            next.manifest = next.manifest && manifestSurvives;
            next.marker = next.marker && markerSurvives ? next.marker : null;
            next.manifestDurable = next.manifest && next.manifestDurable;
            next.markerDurable = next.marker && next.markerDurable;
            next.dirDirty = false;
            next.liveRegistry = next.savedRegistry;
            next.liveCommitCount = next.savedCommitCount;
            next.liveRevision = next.savedRevision;
            next.outcome = null;
            next.receipt = null;
          },
        );
      }
    }
  }

  if (state.phase === "crashed") {
    emit(out, state, "restart/read-receipt", (next) => {
      next.phase = "recovered";
      next.stage = "recovered";
      if (!next.manifest) {
        next.receipt = "Empty";
      } else if (next.liveRegistry && next.marker) {
        next.receipt = "CommittedConfirmed";
      } else if (next.liveRegistry) {
        next.receipt = "PublishIndeterminate";
      } else if (next.marker === "applied" || next.marker === "already-applied") {
        next.receipt = "Invalid";
      } else {
        next.receipt = "Reserved";
      }
    });
  }
  return out;
}

function checkCommit(state) {
  if (state.doubleApplyObserved) {
    return {
      property: "ROP-4",
      message: "retry applied the same commit identity even though the registry already contained it",
    };
  }
  if (state.liveCommitCount > 1) {
    return {
      property: "ROP-4",
      message: "the same commit identity was applied twice in one project lineage",
    };
  }
  if (state.liveCommitCount > 0 && !state.liveRegistry) {
    return {
      property: "ROP-4",
      message: "commit side effects exist without the applied_commits rerun-prevention entry",
    };
  }
  if (state.savedRegistry && !state.liveRegistry) {
    return {
      property: "ROP-4",
      message: "durable applied_commits entry disappeared from the live project lineage",
    };
  }
  if (state.successReported && !state.successLegitimate) {
    return {
      property: "ROP-4",
      message: "commit success was reported without a live registry entry and durable marker publication",
    };
  }
  if (
    state.receipt === "CommittedConfirmed" &&
    (!state.liveRegistry || !state.marker)
  ) {
    return {
      property: "ROP-4",
      message: "CommittedConfirmed does not have both registry authority and a consistent marker",
    };
  }
  return null;
}

// ---------------------------------------------------------------------
// lane driver / evidence
// ---------------------------------------------------------------------

function runCanonical() {
  return [
    explore(
      "recording-checkpoint-recovery",
      initialRecording(),
      (state) => expandRecording(state),
      checkRecording,
    ),
    explore(
      "recording-commit-idempotency",
      initialCommit(),
      (state) => expandCommit(state),
      checkCommit,
    ),
  ];
}

function runControls() {
  const controls = [
    {
      id: "M-ROM-CP-NO-MEDIA-SYNC",
      model: "recording-checkpoint-recovery",
      mutation: "checkpoint-without-media-sync",
      run: () =>
        explore(
          "recording-checkpoint-recovery",
          initialRecording(),
          (state) => expandRecording(state, "checkpoint-without-media-sync"),
          checkRecording,
        ),
    },
    {
      id: "M-ROM-RESUME-SEQ-COLLISION",
      model: "recording-checkpoint-recovery",
      mutation: "resume-reset-seq",
      run: () =>
        explore(
          "recording-checkpoint-recovery",
          initialRecording(),
          (state) => expandRecording(state, "resume-reset-seq"),
          checkRecording,
        ),
    },
    {
      id: "M-ROM-SCAN-DROPS-DURABLE-FRONTIER",
      model: "recording-checkpoint-recovery",
      mutation: "scan-drops-guaranteed-prefix",
      run: () =>
        explore(
          "recording-checkpoint-recovery",
          initialRecording(),
          (state) => expandRecording(state, "scan-drops-guaranteed-prefix"),
          checkRecording,
        ),
    },
    {
      id: "M-ROM-FINALIZE-ILLEGAL-SESSION",
      model: "recording-checkpoint-recovery",
      mutation: "finalize-illegal-session",
      run: () =>
        explore(
          "recording-checkpoint-recovery",
          initialRecording(),
          (state) => expandRecording(state, "finalize-illegal-session"),
          checkRecording,
        ),
    },
    {
      id: "M-ROM-COMMIT-RETRY-IGNORES-REGISTRY",
      model: "recording-commit-idempotency",
      mutation: "retry-ignores-registry",
      run: () =>
        explore(
          "recording-commit-idempotency",
          initialCommit(),
          (state) => expandCommit(state, "retry-ignores-registry"),
          checkCommit,
        ),
    },
    {
      id: "M-ROM-COMMIT-APPLY-WITHOUT-REGISTRY",
      model: "recording-commit-idempotency",
      mutation: "apply-without-registry",
      run: () =>
        explore(
          "recording-commit-idempotency",
          initialCommit(),
          (state) => expandCommit(state, "apply-without-registry"),
          checkCommit,
        ),
    },
  ];

  return controls.map((control) => {
    const result = control.run();
    return {
      id: control.id,
      model: control.model,
      mutation: control.mutation,
      expected: "model-check violation",
      verdict: result.verdict === "fail" ? "killed" : "survived",
      detected_property: result.violation?.property ?? null,
      detection_message: result.violation?.message ?? null,
      states_explored: result.states_explored,
      transitions_explored: result.transitions_explored,
      elapsed_seconds: result.elapsed_seconds,
      counterexample_trace: result.trace ?? null,
    };
  });
}

function usage() {
  console.error(
    "usage: node tools/check-recovery-ordering-model.mjs [--out <json>] [--no-controls]",
  );
}

const args = process.argv.slice(2);
let outPath = null;
let includeControls = true;
for (let index = 0; index < args.length; index += 1) {
  const arg = args[index];
  if (arg === "--out") {
    outPath = args[index + 1];
    index += 1;
  } else if (arg === "--no-controls") {
    includeControls = false;
  } else if (arg === "--help" || arg === "-h") {
    usage();
    process.exit(0);
  } else {
    usage();
    process.exit(2);
  }
}

const started = performance.now();
const canonical = runCanonical();
const controls = includeControls ? runControls() : [];
const canonicalPass = canonical.every((result) => result.verdict === "pass");
const controlsKilled = controls.every((control) => control.verdict === "killed");
const verdict = canonicalPass && controlsKilled ? "pass" : "fail";
const elapsed = (performance.now() - started) / 1000;
const maxSampledRss = Math.max(
  rssBytes(),
  ...canonical.map((result) => result.max_sampled_rss_bytes),
);

const evidence = {
  lane: LANE,
  schema_version: MODEL_VERSION,
  verdict,
  reason: canonicalPass
    ? controlsKilled
      ? "canonical bounded models passed and all negative controls were detected"
      : "one or more negative controls survived"
    : "one or more canonical bounded models violated an ordering property",
  ran_at: new Date().toISOString(),
  environment: {
    node: process.version,
    platform: process.platform,
    arch: process.arch,
  },
  bounds: {
    recording_chunks: MAX_CHUNKS,
    commit_attempts: MAX_COMMIT_ATTEMPTS,
    crash_points:
      "at most one crash per bounded run, at atomic action boundaries before the terminal recording-finalized state; crash loss is any suffix of unsynced media/journal records, plus kept/lost branches for unsynced atomic namespace publications",
  },
  memory: {
    method: "sampled process RSS during the checker process; not an OS-level peak",
    max_sampled_rss_bytes: maxSampledRss,
    peak_memory_bytes: "unmeasured",
  },
  cost: {
    wall_clock_seconds: elapsed,
  },
  models: canonical,
  negative_controls: controls,
  boundary: [
    "journal records and media chunks are atomic units; byte-level CRC, torn-record classification, payload caps, and sequence-gap decoding are owned by the codec Property Tests/Kani proofs",
    "media/journal file creation is assumed to have a stable directory entry; directory sync is evidence in the implementation, not a frontier condition in this model",
    "publish_atomic is modeled as an atomic namespace publication; an unsynced publication may either survive or vanish across a crash",
    "commit success means the live project mutation plus a durable marker under a directory-sync-capable filesystem; it does not mean the project itself was saved. An unsaved mutation and its registry entry vanish together on crash, so reapplication after that reset is recovery in a new lineage rather than a duplicate durable apply",
    "the model checks safety ordering only; liveness, real-time behavior, multi-stream parallelism, concurrent writers, gateway commit journal ordering, and gateway authorization budget/revoke concurrency are outside this lane",
  ],
};

if (outPath) {
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, `${JSON.stringify(evidence, null, 2)}\n`);
}

console.log(JSON.stringify({
  lane: LANE,
  verdict,
  reason: evidence.reason,
  models: canonical.map((result) => ({
    model: result.model,
    verdict: result.verdict,
    states_explored: result.states_explored,
    transitions_explored: result.transitions_explored,
    elapsed_seconds: result.elapsed_seconds,
  })),
  negative_controls: controls.map((control) => ({
    id: control.id,
    verdict: control.verdict,
    detected_property: control.detected_property,
  })),
  wall_clock_seconds: elapsed,
  max_sampled_rss_bytes: maxSampledRss,
}));

process.exit(verdict === "pass" ? 0 : 1);
