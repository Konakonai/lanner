#!/bin/sh
# Extracts the app's strings into po/lanner.pot and merges them into every
# translation. Needs GNU gettext 0.24 or newer (Rust support in xgettext).
set -eu
cd "$(dirname "$0")/.."
# Every file that uses the translation functions.
grep -rl --include='*.rs' 'crate::i18n' src | sort | xgettext --files-from=- --language=Rust --from-code=UTF-8 \
    --keyword=tr --keyword=trn:1,2 --keyword=trc:1c,2 --add-comments=TRANSLATORS: --sort-by-file \
    --package-name=lanner --msgid-bugs-address=https://github.com/Konakonai/lanner/issues -o po/lanner.pot
for po in po/*.po; do
    [ -e "$po" ] || continue
    msgmerge --quiet --update --backup=none "$po" po/lanner.pot
done
