#!/usr/bin/env bash
# Build the server image on this machine, ship it to the AWS machine through S3, migrate, restart.
# The machine never clones the repo and holds no GitHub login; presigned URLs expire before anyone could reuse them
# from SSM command history, and the bucket's lifecycle rule deletes each bundle after a day.
set -euo pipefail
: "${HARNESS_INSTANCE_ID:?}" "${HARNESS_DOMAIN:?}" "${HARNESS_DEPLOY_BUCKET:?}"
: "${HARNESS_SECRETS_FILE:?file holding DATABASE_URL= and VOYAGE_API_KEY= lines}"
export AWS_REGION="${AWS_REGION:-us-east-1}"
s3_profile="${HARNESS_S3_PROFILE:-operator}"
ssm_profile="${HARNESS_SSM_PROFILE:-fleet}"

root=$(git rev-parse --show-toplevel)
tag=$(git rev-parse --short HEAD)
git diff --quiet HEAD || tag="$tag-dirty-$(date +%s)"
image="harness-server:$tag"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

docker build --platform linux/arm64 -t "$image" "$root"
docker save "$image" | gzip > "$work/image.tar.gz"

mkdir "$work/bundle"
cp "$root/deploy/compose.yaml" "$root/deploy/Caddyfile" "$work/bundle/"
(umask 077 && { cat "$HARNESS_SECRETS_FILE"; echo "HARNESS_DOMAIN=$HARNESS_DOMAIN"; echo "HARNESS_IMAGE=$image"; } > "$work/bundle/.env")
tar -C "$work/bundle" -czf "$work/bundle.tgz" .

prefix="s3://$HARNESS_DEPLOY_BUCKET/$tag"
aws s3 cp --only-show-errors --profile "$s3_profile" "$work/image.tar.gz" "$prefix/image.tar.gz"
aws s3 cp --only-show-errors --profile "$s3_profile" "$work/bundle.tgz" "$prefix/bundle.tgz"
image_url=$(aws s3 presign --profile "$s3_profile" --expires-in 600 "$prefix/image.tar.gz")
bundle_url=$(aws s3 presign --profile "$s3_profile" --expires-in 600 "$prefix/bundle.tgz")

remote="set -euo pipefail
mkdir -p /opt/harness && cd /opt/harness
curl -fsS '$image_url' | gunzip | docker load
curl -fsS '$bundle_url' | tar -xz --no-same-owner
chmod 600 .env
docker compose run --rm server harness-server admin migrate
docker compose up -d --remove-orphans
docker image prune -f > /dev/null
docker compose ps --format '{{.Service}} {{.State}}'"
params=$(python3 -I -c 'import json,sys; print(json.dumps({"commands":[sys.argv[1]],"executionTimeout":["1800"]}))' "$remote")
cmd=$(aws ssm send-command --profile "$ssm_profile" --instance-ids "$HARNESS_INSTANCE_ID" \
  --document-name AWS-RunShellScript --parameters "$params" --query Command.CommandId --output text)
status=Pending
while [[ "$status" =~ ^(Pending|InProgress|Delayed)$ ]]; do
  sleep 5
  status=$(aws ssm get-command-invocation --profile "$ssm_profile" --command-id "$cmd" \
    --instance-id "$HARNESS_INSTANCE_ID" --query Status --output text 2>/dev/null || echo Pending)
done
aws ssm get-command-invocation --profile "$ssm_profile" --command-id "$cmd" --instance-id "$HARNESS_INSTANCE_ID" \
  --query '[StandardOutputContent,StandardErrorContent]' --output text | grep -v -E '^(Loaded image|[0-9a-f]{12}: )' || true
[ "$status" = Success ] || { echo "remote deploy: $status" >&2; exit 1; }

for _ in 1 2 3 4 5 6; do
  curl -fsS "https://$HARNESS_DOMAIN/healthz" && echo && exit 0
  sleep 5
done
echo "healthz did not answer" >&2
exit 1
