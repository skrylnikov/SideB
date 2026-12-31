#!/bin/sh
set -eu
cd "$(dirname "$0")"
umask 077
if [ ! -f .env ]; then
  password=$(openssl rand -hex 18)
  (set -C; printf 'SIDEB_PASSWORD=%s\nMUSIC_PATH=./music\n' "$password" > .env)
  printf '%s\n' 'Пароль владельца сохранён в .env'
fi
# Read literal KEY=value lines without executing configuration as shell code.
while IFS='=' read -r name value || [ -n "$name" ]; do
  case "$name" in
    SIDEB_PASSWORD|SIDEB_CONTACT|RUTRACKER_COOKIE|RUTRACKER_USERNAME|RUTRACKER_PASSWORD|FLARESOLVERR_URL|BYPARR_URL|LASTFM_API_KEY|SIDEB_TRACKER_AVAILABILITY|MUSIC_PATH|SIDEB_SIFTMESH_PEERS|SIDEB_SIFTMESH_BIN|SIDEB_SIFTMESH_LIBRARY_BIN|SIDEB_SIFTMESH_DIR|SIDEB_FPCALC|SIDEB_INDEX_PYTHON|SIDEB_CLAP_DIR|SIDEB_AUTO_INDEX)
      export "$name=$value" ;;
  esac
done < .env
export SIDEB_MUSIC="${MUSIC_PATH:-./music}"
if [ "$SIDEB_MUSIC" = ./music ]; then mkdir -p music; fi
exec target/debug/sideb
