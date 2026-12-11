#!/bin/sh
# Signs an app bundle with a self-made, stable code signing certificate that
# lives in its own keychain (created on first use). Because the certificate
# never changes, macOS privacy permissions (Full Disk Access, folder access)
# stay valid across rebuilds. Falls back to an ad-hoc signature if anything fails.
set -e
APP="$1"
NAME="Challenger Local Signing"
KC="$HOME/Library/Keychains/challenger-signing.keychain-db"
PW="challenger-local-signing"

if [ ! -f "$KC" ]; then
    TMP=$(mktemp -d)
    cat > "$TMP/cert.cnf" <<CNF
[req]
distinguished_name = dn
x509_extensions = ext
prompt = no
[dn]
CN = $NAME
[ext]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
CNF
    openssl req -x509 -newkey rsa:2048 -nodes -days 7300 -config "$TMP/cert.cnf" \
        -keyout "$TMP/key.pem" -out "$TMP/cert.pem" >/dev/null 2>&1
    openssl pkcs12 -export -inkey "$TMP/key.pem" -in "$TMP/cert.pem" \
        -name "$NAME" -passout pass:"$PW" -out "$TMP/id.p12" >/dev/null 2>&1
    security create-keychain -p "$PW" "$KC"
    security set-keychain-settings "$KC"
    security unlock-keychain -p "$PW" "$KC"
    security import "$TMP/id.p12" -k "$KC" -P "$PW" -T /usr/bin/codesign >/dev/null
    security set-key-partition-list -S apple-tool:,apple: -s -k "$PW" "$KC" >/dev/null 2>&1 || true
    rm -rf "$TMP"
fi

security unlock-keychain -p "$PW" "$KC"
if codesign --force --deep --keychain "$KC" --sign "$NAME" "$APP" >/dev/null 2>&1; then
    echo "Signed with \"$NAME\""
else
    codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
    echo "Warning: stable signing failed, used ad-hoc signature"
fi
