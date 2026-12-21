#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage:
  artifact-store.sh upload <circuit> <version> <artifact-path>
  artifact-store.sh fetch <circuit> <version> <sha256> <output-path>
  artifact-store.sh lifecycle

Environment: ARTIFACT_BUCKET (required), AWS_REGION or AWS_DEFAULT_REGION.
Keys: <circuit>/<version>/<sha256>/<basename>
EOF
}

command="${1:-}"
circuit=""
if [[ "$command" == "upload" || "$command" == "fetch" ]]; then
  circuit="${2:?circuit is required}"
  version="${3:?version is required}"
fi
bucket="${ARTIFACT_BUCKET:?Set ARTIFACT_BUCKET}"

case "$command" in
  lifecycle)
    lifecycle_file=$(mktemp)
    cat > "$lifecycle_file" <<'JSON'
{"Rules":[{"ID":"hot-to-cold","Status":"Enabled","Filter":{"Prefix":"circuits/"},"Transitions":[{"Days":30,"StorageClass":"STANDARD_IA"},{"Days":90,"StorageClass":"GLACIER_IR"}],"Expiration":{"Days":365},"NoncurrentVersionExpiration":{"NoncurrentDays":30}}]}
JSON
    aws s3api put-bucket-lifecycle-configuration --bucket "$bucket" --lifecycle-configuration "file://${lifecycle_file}"
    rm -f "$lifecycle_file"
    echo "Lifecycle policy applied to s3://${bucket}"
    ;;
  upload)
    artifact="${4:?artifact path is required}"
    [[ -f "$artifact" ]] || { echo "Artifact not found: $artifact" >&2; exit 1; }
    hash=$(sha256sum "$artifact" | awk '{print $1}')
    key="circuits/${circuit}/${version}/${hash}/$(basename "$artifact")"
    aws s3api put-object --bucket "$bucket" --key "$key" --body "$artifact" --checksum-algorithm SHA256
    echo "$key"
    ;;
  fetch)
    hash="${4:?sha256 is required}"
    output="${5:?output path is required}"
    key="circuits/${circuit}/${version}/${hash}/$(basename "$output")"
    aws s3 cp "s3://${bucket}/${key}" "$output" >/dev/null
    actual=$(sha256sum "$output" | awk '{print $1}')
    [[ "$actual" == "$hash" ]] || { rm -f "$output"; echo "Integrity verification failed" >&2; exit 1; }
    echo "$output"
    ;;
  *) usage; exit 2 ;;
esac
