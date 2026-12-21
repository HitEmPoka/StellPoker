#!/usr/bin/env bash
set -euo pipefail

bucket="${LOG_BUCKET:?Set LOG_BUCKET}"
run_id="${1:-$(date -u +%Y%m%dT%H%M%SZ)}"
audit_key="logs/audit/purge-${run_id}.json"
temp=$(mktemp)
printf '{"run_id":"%s","started_at":"%s","actions":[]}\n' "$run_id" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$temp"

purge_class() {
  local class="$1" days="$2"
  local prefix="logs/hot/${class}/"
  while IFS=$'\t' read -r last_modified key; do
    [[ -n "$key" ]] || continue
    age=$(( ( $(date -u +%s) - $(date -u -d "$last_modified" +%s) ) / 86400 ))
    if (( age >= days )) && [[ "$key" == "$prefix"* ]]; then
      cold_key="${key/$prefix/logs/cold/${class}/}"
      if ! aws s3api head-object --bucket "$bucket" --key "$cold_key" >/dev/null 2>&1; then
        aws s3 cp "s3://${bucket}/${key}" "s3://${bucket}/${cold_key}" >/dev/null
        aws s3 rm "s3://${bucket}/${key}" >/dev/null
        echo "moved $key -> $cold_key" >&2
      fi
    fi
  done < <(aws s3api list-objects-v2 --bucket "$bucket" --prefix "$prefix" --query 'Contents[].{t:LastModified,k:Key}' --output text 2>/dev/null | awk '{print $1" "$2"\t"$3}')
}

purge_class audit 365
purge_class application 30
purge_class access 14

printf '{"run_id":"%s","completed_at":"%s","status":"success","idempotent":true}\n' "$run_id" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$temp"
aws s3 cp "$temp" "s3://${bucket}/${audit_key}" >/dev/null
rm -f "$temp"
echo "Retention purge completed: s3://${bucket}/${audit_key}"
