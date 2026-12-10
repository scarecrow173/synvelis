#!/usr/bin/env bash
set -u
status=0
step() {
  printf '\n== %s ==\n' "$1"
}
step native
bash evidence/sv659/slice48-native.sh || status=1
step mutation
bash evidence/sv659/slice48-mutation.sh || status=1
step finalize-initial
python evidence/sv659/slice48-finalize.py || status=1
step docs
python evidence/sv659/slice48-update-docs.py || status=1
step prek-stage
git add crates/synvelis-gateway/tests/formal_journal docs/specs/formal-verification.md docs/designs/issue-659-verification-redesign.md docs/test-specs/issue-659-verification-redesign.md evidence/sv659 || status=1
step prek-first
bash evidence/sv659/slice48-prek.sh || true
git add crates/synvelis-gateway/tests/formal_journal docs/specs/formal-verification.md docs/designs/issue-659-verification-redesign.md docs/test-specs/issue-659-verification-redesign.md evidence/sv659 || status=1
step prek-final
bash evidence/sv659/slice48-prek.sh || true
step finalize-final
python evidence/sv659/slice48-finalize.py || status=1
step verify
python evidence/sv659/slice48-verify-final.py || status=1
printf 'slice48 post-regression status=%s\n' "$status"
exit "$status"
