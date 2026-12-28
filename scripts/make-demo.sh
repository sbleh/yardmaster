#!/usr/bin/env bash
# Demo repositories for screenshots: /tmp/ym-demo/{shop,api} with branches by
# several people (and an agent) at different ages and states, plus a stand-in
# `gh` (/tmp/ym-demo/bin/gh) that serves made-up pull requests, checks and
# reviews for "acme/shop". The pull requests are sample data for screenshots
# only; nothing is fetched from GitHub.
#
#   scripts/make-demo.sh
#   PATH=/tmp/ym-demo/bin:$PATH scripts/screenshot.sh out.png 12 /tmp/ym-demo/settings.json
set -euo pipefail

D=/tmp/ym-demo
rm -rf "$D"
mkdir -p "$D/bin"
export GIT_CONFIG_GLOBAL="$D/gitconfig" GIT_CONFIG_NOSYSTEM=1
printf '[init]\n\tdefaultBranch = main\n[commit]\n\tgpgsign = false\n[protocol "file"]\n\tallow = always\n' > "$GIT_CONFIG_GLOBAL"

now=$(date +%s)
# commit <dir> <author> <email> <days ago> <message> [file]
commit() {
  local dir=$1 who=$2 mail=$3 days=$4 msg=$5 file=${6:-notes.md}
  local t=$((now - days * 86400 - RANDOM % 7200))
  echo "$msg" >> "$dir/$file"
  git -C "$dir" add -A
  GIT_AUTHOR_NAME=$who GIT_AUTHOR_EMAIL=$mail GIT_COMMITTER_NAME=$who GIT_COMMITTER_EMAIL=$mail \
  GIT_AUTHOR_DATE="$t +0000" GIT_COMMITTER_DATE="$t +0000" \
    git -C "$dir" commit -q -m "$msg"
}
branch() { git -C "$1" checkout -q -b "$2" "${3:-dev}"; }
merge() { # merge <dir> <into> <branch> <author> <email> <days ago>
  local t=$((now - $6 * 86400))
  git -C "$1" checkout -q "$2"
  GIT_AUTHOR_NAME=$4 GIT_AUTHOR_EMAIL=$5 GIT_COMMITTER_NAME=$4 GIT_COMMITTER_EMAIL=$5 \
  GIT_AUTHOR_DATE="$t +0000" GIT_COMMITTER_DATE="$t +0000" \
    git -C "$1" merge -q --no-ff -m "Merge branch '$3' into $2" "$3"
}

A="Alice Smith"; AE=alice@example.com
B="Bob Jones"; BE=bob@example.com
C="Carol Diaz"; CE=carol@example.com
V="Dave Kim"; VE=dave@example.com
AI="Claude"; AIE=noreply@example.com

# --- ui-kit (submodule of shop and api) ---------------------------------
U=$D/ui-kit-src
git init -q "$U"
commit "$U" "$C" "$CE" 100 "chore: init ui kit" README.md
for i in 1 2 3; do commit "$U" "$C" "$CE" $((80 - i * 15)) "feat: component $i" ui.txt; done
branch "$U" alice/checkout-redesign main
commit "$U" "$A" "$AE" 3 "feat: checkout stepper" ui.txt
git -C "$U" checkout -q main
git clone -q --bare "$U" "$D/ui-kit.git"
rm -rf "$U"
add_ui_kit() { # <dir>
  git -C "$1" submodule --quiet add "$D/ui-kit.git" packages/ui-kit
  git -C "$1/packages/ui-kit" checkout -q main
}

# --- shop ---------------------------------------------------------------
S=$D/shop
git init -q "$S"
add_ui_kit "$S"
commit "$S" "$A" "$AE" 120 "chore: project skeleton" README.md
for i in $(seq 1 12); do commit "$S" "$B" "$BE" $((110 - i * 6)) "feat: catalogue step $i" src.txt; done
branch "$S" staging main
branch "$S" dev staging
for i in $(seq 1 6); do commit "$S" "$C" "$CE" $((40 - i * 4)) "feat(cart): improvement $i" cart.txt; done
merge "$S" staging dev "$C" "$CE" 14
merge "$S" main staging "$A" "$AE" 13

branch "$S" bob/onboarding-copy
commit "$S" "$B" "$BE" 9 "copy: friendlier onboarding"
merge "$S" dev bob/onboarding-copy "$B" "$BE" 8

branch "$S" dave/old-experiment dev~3
commit "$S" "$V" "$VE" 45 "spike: GraphQL gateway"
commit "$S" "$V" "$VE" 44 "spike: schema stitching"

branch "$S" alice/legacy-api-cleanup dev~2
commit "$S" "$A" "$AE" 26 "refactor: drop v1 endpoints"

branch "$S" carol/release-notes
commit "$S" "$C" "$CE" 6 "docs: release notes 2.4"

branch "$S" alice/checkout-redesign
for i in 1 2 3 4 5; do commit "$S" "$A" "$AE" $((4 - i / 2)) "feat(checkout): redesign part $i" checkout.txt; done

branch "$S" carol/payment-retries
commit "$S" "$C" "$CE" 3 "feat(payments): retry declined cards"
commit "$S" "$C" "$CE" 2 "test(payments): retry matrix"

branch "$S" bob/search-filters
commit "$S" "$B" "$BE" 1 "feat(search): price and brand filters"

branch "$S" claude/fix-cart-rounding
commit "$S" "$AI" "$AIE" 0 "fix(cart): round totals per line, not per order"

git -C "$S" checkout -q dev
commit "$S" "$A" "$AE" 0 "chore: bump dependencies"

git init -q --bare "$D/shop-remote.git"
git -C "$S" remote add origin "$D/shop-remote.git"
git -C "$S" push -q origin --all
git -C "$S" fetch -q origin
# Keep only the branches people work on locally.
for b in $(git -C "$S" for-each-ref --format='%(refname:short)' refs/heads); do
  case $b in dev|alice/*) ;; *) git -C "$S" branch -q -D "$b" ;; esac
done
git -C "$S" branch -q --set-upstream-to=origin/dev dev
git -C "$S" branch -q --set-upstream-to=origin/alice/checkout-redesign alice/checkout-redesign
git -C "$S" branch -q --set-upstream-to=origin/alice/legacy-api-cleanup alice/legacy-api-cleanup
# Present it as a GitHub repository (pull requests come from the demo `gh`).
git -C "$S" remote set-url origin https://github.com/acme/shop.git
echo "draft" >> "$S/checkout.txt"

# --- api ----------------------------------------------------------------
P=$D/api
git init -q "$P"
add_ui_kit "$P"
commit "$P" "$V" "$VE" 60 "chore: init api" README.md
for i in 1 2 3 4; do commit "$P" "$V" "$VE" $((50 - i * 8)) "feat: endpoint $i" api.txt; done
branch "$P" dev main
commit "$P" "$B" "$BE" 2 "feat: rate limits"
branch "$P" alice/checkout-redesign dev
commit "$P" "$A" "$AE" 2 "feat: checkout session endpoint"
git -C "$P" checkout -q dev

# --- demo pull requests (sample data) -----------------------------------
sha() { git -C "$S" rev-parse "origin/$1"; }
pr() { # number branch state draft merged author title days-ago reviewers
  local merged=null; [[ $5 == yes ]] && merged="\"$(date -u -d "@$((now - $8 * 86400))" +%FT%TZ)\""
  printf '{"number":%s,"title":"%s","html_url":"https://github.com/acme/shop/pull/%s","state":"%s","draft":%s,"merged_at":%s,"head":{"ref":"%s","sha":"%s","repo":{"full_name":"acme/shop"}},"base":{"ref":"dev"},"user":{"login":"%s"},"updated_at":"%s","requested_reviewers":%s}' \
    "$1" "$7" "$1" "$3" "$4" "$merged" "$2" "$(sha "$2")" "$6" "$(date -u -d "@$((now - $8 * 86400))" +%FT%TZ)" "$9"
}
{
  echo "["
  pr 142 alice/checkout-redesign open false no alice "Checkout redesign" 0 '[{"login":"bob"}]'; echo ","
  pr 141 carol/payment-retries open false no carol "Retry declined cards" 1 '[]'; echo ","
  pr 143 claude/fix-cart-rounding open false no carol "Round cart totals per line" 0 '[{"login":"alice"}]'; echo ","
  pr 140 bob/search-filters open true no bob "Search filters" 1 '[]'; echo ","
  pr 131 carol/release-notes closed false yes carol "Release notes 2.4" 5 '[]'; echo ","
  pr 120 alice/legacy-api-cleanup closed false no alice "Drop v1 endpoints" 20 '[]'
  echo "]"
} > "$D/pulls.json"
checks() { echo "{\"check_runs\":[$2]}" > "$D/checks-$(sha "$1").json"; }
checks alice/checkout-redesign '{"status":"completed","conclusion":"success"},{"status":"completed","conclusion":"success"}'
checks carol/payment-retries '{"status":"completed","conclusion":"failure"},{"status":"completed","conclusion":"success"}'
checks claude/fix-cart-rounding '{"status":"in_progress"},{"status":"completed","conclusion":"success"}'
echo '[{"user":{"login":"bob"},"state":"APPROVED"}]' > "$D/reviews-141.json"

cat > "$D/bin/gh" <<'GH'
#!/usr/bin/env bash
# Stand-in for the GitHub CLI serving the demo's sample data (screenshots only).
D=/tmp/ym-demo
path=${@: -1}
case $path in
  user) echo '{"login":"alice"}' ;;
  repos/acme/shop/pulls\?*) cat "$D/pulls.json" ;;
  repos/acme/shop/commits/*/check-runs*) s=${path#repos/acme/shop/commits/}; s=${s%%/*}
    cat "$D/checks-$s.json" 2>/dev/null || echo '{"check_runs":[]}' ;;
  repos/acme/shop/commits/*/status) echo '{"state":"success","total_count":0}' ;;
  repos/acme/shop/pulls/*/reviews*) n=${path#repos/acme/shop/pulls/}; n=${n%%/*}
    cat "$D/reviews-$n.json" 2>/dev/null || echo '[]' ;;
  *) echo "demo gh: unknown path $path" >&2; exit 1 ;;
esac
GH
chmod +x "$D/bin/gh"

cat > "$D/settings.json" <<EOF
{
  "repositories": [ { "path": "$S" }, { "path": "$P" } ],
  "fetch": { "auto_fetch": false, "fetch_on_open": false },
  "repos": { "$S": { "default_branch": "dev", "branch_order": ["main", "staging", "dev"] } }
}
EOF
echo "demo ready: $D (PATH=$D/bin:\$PATH for the sample pull requests)"
