#!/bin/sh
# Plants one realistic bug at a time in a scratch copy of the crate and
# checks that the test suite fails. Exit status 0 means every bug was caught.
set -u
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d "${TMPDIR:-/tmp}/loamstead-bugs.XXXXXX")
target=${CARGO_TARGET_DIR:-$work/target}
trap 'rm -rf "$work"' EXIT INT TERM

# replace FILE OLD NEW: OLD must occur exactly once.
replace() {
  perl -e '
    my ($f, $old, $new) = @ARGV;
    $old =~ s/\\n/\n/g; $new =~ s/\\n/\n/g;
    open(my $h, "<", $f) or die "open $f"; local $/; my $s = <$h>; close $h;
    my $n = () = $s =~ /\Q$old\E/g;
    if ($n != 1) { print STDERR "pattern found $n times in $f\n"; exit 2 }
    $s =~ s/\Q$old\E/$new/;
    open($h, ">", $f) or die; print $h $s; close $h;' "$@"
}

caught=0
missed=0
fresh_copy() {
  rm -rf "$work/crate"
  mkdir -p "$work/crate"
  # README.md is compiled as a doctest, so it must come along.
  cp -R "$root/src" "$root/tests" "$root/Cargo.toml" "$root/rust-toolchain.toml" "$root/README.md" "$work/crate/"
  [ -f "$root/Cargo.lock" ] && cp "$root/Cargo.lock" "$work/crate/"
}

# The unmodified copy must pass, or every plant would look caught.
fresh_copy
if ! (cd "$work/crate" && CARGO_TARGET_DIR="$target" cargo test --quiet --no-fail-fast >"$work/log" 2>&1); then
  echo "the unmodified copy fails its tests:"; tail -20 "$work/log"; exit 1
fi
echo "baseline passes"

plant() {
  name=$1; file=$2; old=$3; new=$4
  fresh_copy
  if ! replace "$work/crate/$file" "$old" "$new"; then
    echo "SETUP FAILED  $name"; missed=$((missed + 1)); return
  fi
  if (cd "$work/crate" && CARGO_TARGET_DIR="$target" cargo test --quiet --no-fail-fast >"$work/log" 2>&1); then
    echo "MISSED  $name"; missed=$((missed + 1))
  elif grep -q '^error\[E' "$work/log"; then
    # A plant that does not compile tests nothing.
    echo "BROKEN  $name (does not compile)"; missed=$((missed + 1))
  else
    first=$(grep -m1 -E "^test .* FAILED|panicked at|^error" "$work/log" || echo "build or test failure")
    echo "caught  $name"
    echo "        $first"
    caught=$((caught + 1))
  fi
}

plant "k-NN prunes with the max distance instead of the min distance" \
  src/rtree/query.rs \
  'let md = e.rect.min_dist2(p);' \
  'let md = e.rect.max_dist2(p);'

plant "condense-tree keeps only the last dissolved node's orphans" \
  src/rtree/mod.rs \
  'orphans.push((level, entries));' \
  'orphans = vec![(level, entries)];'

plant "forced reinsert repeated at the same level" \
  src/rtree/mod.rs \
  '&& ctx.reinserted & (1 << level) == 0;' \
  ';'

plant "Hilbert exchange step rotates only one axis" \
  src/hilbert.rs \
  'x[0] ^= t;\n                x[i] ^= t;\n            }\n        }\n        q >>= 1;' \
  'x[i] ^= t;\n            }\n        }\n        q >>= 1;'

plant "MBR not enlarged above the parent after insert" \
  src/rtree/mod.rs \
  'self.touch(p);\n                        }\n                        n = p;' \
  'self.touch(p);\n                        }\n                        return;'

plant "grid window reports items from the wrong cell (duplicate filter)" \
  src/grid.rs \
  'self.coord(i, r.min[i].max_c(q.min[i]))' \
  'self.coord(i, r.min[i])'

plant "copy-on-write save skips ancestors of moved pages" \
  src/disk.rs \
  'if !self.dirty[i] && !child_moved && self.page_of[i] != NO_PAGE {' \
  'if !self.dirty[i] && self.page_of[i] != NO_PAGE {'

plant "save trusts page numbers from an older generation of the file" \
  src/disk.rs \
  'if self.saved_to != pf.id || self.saved_gen != pf.header.generation {' \
  'if self.saved_to != pf.id {'

plant "replacing the tree in a file never frees the old tree's pages" \
  src/disk.rs \
  'pf.pending_free.extend(old);' \
  'drop(old);'

plant "new free list forgets the pages of the previous free list" \
  src/disk.rs \
  'next_free.extend(pf.free_list_pages.iter().copied());' \
  ''

plant "a closed stdout pipe is reported as an error" \
  src/main.rs \
  'Err(Fail::Io(e)) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,' \
  ''

plant "i64 squared distances drop the carry" \
  src/geom.rs \
  'WideDist { hi: a.hi + b.hi + carry as u64, lo }' \
  'WideDist { hi: a.hi + b.hi, lo }'

plant "choose-subtree ignores the margin when every area is zero" \
  src/rtree/mod.rs \
  'let key = (e.rect.enlargement(r), e.rect.margin_enlargement(r), e.rect.area());' \
  'let key = (e.rect.enlargement(r), 0.0, e.rect.area());'

plant "grid k-NN drops a second item with the same id" \
  src/grid.rs \
  'if seen.insert(slot) {' \
  'if seen.insert(*id as u32) {'

echo "$caught caught, $missed missed"
[ "$missed" -eq 0 ]
