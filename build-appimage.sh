#!/usr/bin/env bash
# Compila MiauJoy en modo release y lo empaqueta como AppImage tipo 2 en release/.
#
# Requisitos en CachyOS:  sudo pacman -S --needed rust squashfs-tools
# Uso:                    bash build-appimage.sh
#
# Si está instalado cargo-zigbuild, el binario se enlaza contra glibc 2.31 y funciona también en
# distribuciones más viejas; si no, sirve para la glibc de esta máquina o posterior.
#
# El runtime (carpeta runtime/) está escrito en Rust: en vez de montar con FUSE extrae la imagen
# una vez a ~/.cache/miaujoy-appimage/ y la ejecuta. No requiere fuse2.
set -euo pipefail
cd "$(dirname "$0")"

VERSION=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
TARGET=x86_64-unknown-linux-gnu
T="${CARGO_TARGET_DIR:-$PWD/target}"
export CARGO_TARGET_DIR="$T"
if command -v cargo-zigbuild >/dev/null; then
    BUILD=(cargo zigbuild --release --target "$TARGET.2.31")
else
    BUILD=(cargo build --release --target "$TARGET")
fi

# Con panic=abort las tablas de unwind no se usan: quitarlas aligera el binario.
export RUSTFLAGS="-C target-cpu=x86-64-v2 -C force-unwind-tables=no"

echo ">> Compilando MiauJoy $VERSION…"
"${BUILD[@]}"
echo ">> Compilando el runtime AppImage…"
"${BUILD[@]}" --manifest-path runtime/Cargo.toml
BIN="$T/$TARGET/release"

APPDIR=build/MiauJoy.AppDir
rm -rf build
mkdir -p "$APPDIR/usr/bin" release
install -m755 "$BIN/miaujoy" "$APPDIR/usr/bin/miaujoy"
install -m644 packaging/miaujoy.desktop packaging/miaujoy.svg "$APPDIR/"
ln -s miaujoy.svg "$APPDIR/.DirIcon"
cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
exec "$(dirname "$(readlink -f "$0")")/usr/bin/miaujoy" "$@"
RUN
chmod 755 "$APPDIR/AppRun"

echo ">> Creando la imagen squashfs (xz)…"
mksquashfs "$APPDIR" build/app.squashfs -root-owned -noappend -comp xz -Xbcj x86 -Xdict-size 100% -b 1M -quiet -no-progress

OUT="release/MiauJoy-x86_64.AppImage"
cp "$BIN/miaujoy-appimage-runtime" build/runtime
# Marca mágica AppImage tipo 2: bytes 8..10 = 'A' 'I' 0x02
printf 'AI\x02' | dd of=build/runtime bs=1 seek=8 conv=notrunc status=none
cat build/runtime build/app.squashfs > "$OUT"
chmod 755 "$OUT"

# Lo que lee el actualizador de la app.
echo "$VERSION" > release/version.txt
printf '{\n  "version": "%s",\n  "file": "%s",\n  "size": %s,\n  "sha256": "%s"\n}\n' \
    "$VERSION" "$(basename "$OUT")" "$(stat -c%s "$OUT")" "$(sha256sum "$OUT" | cut -d' ' -f1)" > release/manifest.json
echo ">> Listo: $OUT ($(du -h "$OUT" | cut -f1))"
