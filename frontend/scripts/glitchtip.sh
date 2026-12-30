# Only the upstream runner and provisioned release machines use the upstream DSN.
if [[ "${GITHUB_REPOSITORY:-}" != "mitchross/radar-ng" && ! -r "$HOME/.radar-ng/glitchtip-token" ]]; then
  return 0
fi
if [[ ! "$(git remote get-url origin 2>/dev/null || true)" =~ github\.com[:/]mitchross/radar-ng(\.git)?$ ]]; then
  return 0
fi
if [[ "${1:-}" != "web" ]]; then
  # Resolve the same .env files and identity as Expo, even from frontend/ios.
  if ! (cd "$(dirname "${BASH_SOURCE[0]}")/.." && NODE_ENV=production node -e '
    require("@expo/env").load(process.cwd(), { silent: true });
    const identity = require("./identity");
    if (identity.defaultServerUrl !== "https://radar-ng-api.vanillax.me" ||
        process.env.EXPO_PUBLIC_GLITCHTIP_DSN !== undefined) process.exit(1);
  '); then
    return 0
  fi
  export EXPO_PUBLIC_GLITCHTIP_DSN=https://a8101ee4598b4275a52ae2c0c8985949@ingest-glitchtip.vanillax.me/1
fi
export SENTRY_URL=https://glitchtip.vanillax.me/
export SENTRY_ORG=homelab
export SENTRY_PROJECT=radar-ng
export SENTRY_DISABLE_UPDATE_CHECK=true
export SENTRY_ALLOW_FAILURE=true
if [[ -r "$HOME/.radar-ng/glitchtip-token" ]]; then
  SENTRY_AUTH_TOKEN="$(< "$HOME/.radar-ng/glitchtip-token")"
  export SENTRY_AUTH_TOKEN
fi
