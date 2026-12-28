#!/usr/bin/env bash
# Creates sample repositories for manual testing and screenshots.
#
#   scripts/make-fixtures.sh [dir]   (default: /tmp/ym-fixtures)
#
# Produces:
#   <dir>/remote-app.git   bare "origin" for app
#   <dir>/app              branches, merges (incl. no-ff and octopus), tags,
#                          a stash, dirty + untracked files, remote branches,
#                          ahead/behind upstream, two submodules (on
#                          branches with upstreams, both behind their
#                          remote); default branch dev (origin/HEAD);
#                          origin/staging and origin/nightly (pinned lanes)
#   <dir>/lib-ui, <dir>/lib-logic   the submodule sources
#   <dir>/settings.json    app settings preloading app, lib-ui, lib-logic
set -euo pipefail
dir=${1:-/tmp/ym-fixtures}
rm -rf "$dir"; mkdir -p "$dir"; cd "$dir"
export GIT_AUTHOR_NAME="Ada Lovelace" GIT_AUTHOR_EMAIL="ada@example.com"
export GIT_COMMITTER_NAME="Ada Lovelace" GIT_COMMITTER_EMAIL="ada@example.com"
t=1764000000
commit() { # commit <msg> [author]
  t=$((t + 3600)); local a=${2:-Ada Lovelace}
  GIT_AUTHOR_DATE="$t +0100" GIT_COMMITTER_DATE="$t +0100" GIT_AUTHOR_NAME="$a" \
    git commit -q --allow-empty -m "$1"
}
edit() { echo "$2" >> "$1"; git add "$1"; }

for lib in lib-ui lib-logic; do
  git init -q -b main "$lib"; (cd "$lib"
    edit README.md "# $lib"; commit "chore: init $lib"
    for i in 1 2 3; do edit "src$i.txt" "v$i"; commit "feat($lib): part $i" "Grace Hopper"; done
    git checkout -q -b feature/tokens; edit tokens.txt t; commit "feat: tokens" "Linus T"
    git checkout -q main)
done

git init -q --bare remote-app.git
git init -q -b main app; cd app
git remote add origin ../remote-app.git
edit README.md "# app"; commit "chore: initial commit"
edit src.txt a; commit "feat: add core module"
git -c protocol.file.allow=always submodule -q add ../lib-ui libs/ui
git -c protocol.file.allow=always submodule -q add ../lib-logic libs/logic
commit "chore: add ui and logic submodules"
git tag -a v1.0.0 -m "Release 1.0.0"
git checkout -q -b dev
for i in 1 2; do edit dev.txt "d$i"; commit "feat(dev): step $i" "Grace Hopper"; done
git checkout -q -b feature/login
edit login.txt l1; commit "feat(login): form" "Linus T"
edit login.txt l2; commit "fix(login): validation" "Linus T"
git checkout -q dev; edit dev.txt d3; commit "docs: nightly notes" "Grace Hopper"
git merge -q --no-ff feature/login -m "Merge branch 'feature/login' into dev"
git checkout -q -b fix/crash main; edit crash.txt c; commit "fix: crash on start" "Margaret H"
git checkout -q main; git merge -q --no-ff fix/crash -m "Merge branch 'fix/crash'"
git tag v1.0.1
git checkout -q -b topic/a dev; edit a.txt a; commit "feat: topic a"
git checkout -q -b topic/b dev; edit b.txt b; commit "feat: topic b"
git checkout -q -b topic/c dev; edit c.txt c; commit "feat: topic c"
git checkout -q dev; git merge -q --no-ff topic/a topic/b topic/c -m "Merge topics a, b and c (octopus)"
(cd libs/ui && git checkout -q feature/tokens) && git add libs/ui && commit "chore(ui): bump ui submodule"
git merge -q --no-ff main -m "Merge branch 'main' into dev"
for i in $(seq 1 40); do edit hist.txt "h$i"; commit "chore: history filler $i" "Bot"; done
git push -q origin main dev feature/login --tags 2>/dev/null
git checkout -q -b release/1.1 dev; edit rel.txt r; commit "chore: release 1.1"; git push -q -u origin release/1.1 2>/dev/null
# Long-lived lanes (pinned by default), only on origin: staging = main +
# dev, nightly = staging + a build commit.
git checkout -q -b staging main; t=$((t + 3600))
GIT_AUTHOR_DATE="$t +0100" GIT_COMMITTER_DATE="$t +0100" \
  git merge -q --no-ff dev -m "Merge branch 'dev' into staging"
git checkout -q -b nightly staging; edit nightly.txt n; commit "chore: nightly build" "Bot"
git push -q origin staging nightly 2>/dev/null
git checkout -q dev; git branch -D -q staging nightly
git checkout -q dev; edit dev.txt "local only"; commit "wip: local only commit"
git branch -u origin/dev >/dev/null
git branch -q gone-branch main; git branch -D -q topic/c
echo stashed >> src.txt; git stash push -q -m "WIP on dev: experiment"
echo dirty >> README.md; echo new > untracked.txt
(cd libs/logic && echo x >> src1.txt)
# Multi-repo actions: app's default branch is dev (origin/HEAD), the libs'
# is main; feature/tokens exists in app, libs/ui (checked out, tracking) and
# only on the remote of libs/logic.
git symbolic-ref refs/remotes/origin/HEAD refs/remotes/origin/dev
git branch -q feature/tokens v1.0.0
(cd libs/logic && git fetch -q origin)
cd ..
# Upstream commits for "Pull incl. submodules" (libs/ui tracks
# origin/feature/tokens, libs/logic tracks origin/main).
(cd lib-ui && git checkout -q feature/tokens && edit tokens.txt t2 && commit "feat: more tokens" "Linus T" && git checkout -q main)
(cd lib-logic && edit src4.txt v4 && commit "feat(lib-logic): part 4" "Grace Hopper")
cat > settings.json <<JSON
{
  "repositories": [
    { "path": "$dir/app" },
    { "path": "$dir/lib-ui" },
    { "path": "$dir/lib-logic" }
  ]
}
JSON
echo "fixtures in $dir (settings: $dir/settings.json)"
