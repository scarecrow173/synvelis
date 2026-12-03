import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

const [log, exitCode, testedSha] = process.argv.slice(2);
assert.equal(exitCode, "0", "canonical lane must exit successfully");
assert.match(testedSha, /^[a-f0-9]{40}$/u);
const transcript = readFileSync(log, "utf8");
assert.match(transcript, /test result: ok\. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out/u);
const rows = [...transcript.matchAll(/tim03-capability-matrix (\{[^\r\n]+\})/gu)]
  .map(([, row]) => JSON.parse(row));
assert.equal(new Set(rows.map((row) => row.case_id)).size, rows.length);
for (const format of ["clap", "vst3"]) {
  const formatRows = rows.filter((row) => row.format === format);
  const byVerdict = (verdict) => formatRows.filter((row) => row.verdict === verdict);
  assert.equal(formatRows.length, 12);
  assert.equal(byVerdict("Unsupported").length, 7);
  assert.equal(byVerdict("Unknown").length, 1);
  assert.equal(byVerdict("NotRun").length, 1);
  assert.equal(byVerdict("Pass").length, 3);
  const positive = formatRows.find((row) => row.capability_cell === "gain-single-offset-100");
  const faultTiming = formatRows.find((row) => row.capability_cell === "fault-timing");
  const fullFault = formatRows.find((row) => row.capability_cell === "full-fault-matrix");
  const instrument = formatRows.find((row) => row.capability_cell === "instrument-timing");
  assert.equal(faultTiming.verdict, "Pass");
  assert.equal(faultTiming.precision, "FrameAccurateEvents");
  assert.equal(fullFault.verdict, "Unsupported");
  assert.equal(fullFault.unsupported.boundary, "Upstream");
  assert.equal(positive.precision, "FrameAccurateEvents");
  assert.equal(positive.production_wiring.uncertified_baseline.attached_claim, "Unknown");
  assert.equal(positive.production_wiring.certified.attached_claim, positive.precision);
  assert.equal(positive.measurement_provenance.head_sha, testedSha);
  assert.equal(positive.measurement_provenance.rf628.verdict, "Integrated");
  assert.equal(positive.measurement_provenance.rf628.run_metadata.result, "pass");
  assert.equal(positive.measurement_provenance.rf628.run_metadata.level, "os-l1");
  assert.equal(
    positive.measurement_provenance.rf628.run_metadata.expected,
    positive.measurement_provenance.rf628.run_metadata.observed,
  );
  assert.match(
    positive.measurement_provenance.rf628.input_materialization,
    /PcmFixture::sample_at/u,
  );
  positive.measurement_provenance.canonical_exit_code = Number(exitCode);
  assert.equal(instrument.verdict, "Pass");
  assert.equal(instrument.precision, "FrameAccurateEvents");
  assert.equal(instrument.measurement_provenance.head_sha, testedSha);
  assert.equal(instrument.measurement_provenance.rf628.verdict, "Integrated");
  assert.equal(instrument.measurement_provenance.rf628.run_metadata.level, "os-l1");
  assert.equal(
    instrument.measurement_provenance.rf628.run_metadata.expected,
    instrument.measurement_provenance.rf628.run_metadata.observed,
  );
  assert.equal(instrument.oracle.observation.onset_output_frame, 612);
  assert.equal(instrument.oracle.observation.measured_first_nonzero_frame, 612);
  assert.equal(instrument.oracle.observation.onset_sample, -1.0);
  assert.equal(instrument.production_wiring.caller_supplied_transport_info, false);
  assert.equal(instrument.production_wiring.direct_endpoint_injection, false);
  instrument.measurement_provenance.canonical_exit_code = Number(exitCode);
}
assert.equal(rows.length, 24);
for (const row of rows) console.log(JSON.stringify(row));
