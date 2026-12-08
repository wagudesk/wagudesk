#!/bin/sh
# Once per customer stack: a private CA and server certs for the services
# IronClaw talks to over TLS (it verifies them: rustls + SSL_CERT_FILE):
#   postgres  (DB; IronClaw refuses cleartext)
#   mcp-site  (hosted MCP endpoints must be https on the default port)
# Files: /pki/<name>.crt|.key, ca.crt, bundle.pem (system roots + CA).
# The CA key is deleted once the certs are signed; adding a service means a
# new pki volume (all certs reissued).
set -eu
apk add --no-cache openssl >/dev/null
cd /pki
names="postgres:999 mcp-site:1000"   # <name>:<uid of the service reading the key>
missing=0
for nu in $names; do [ -e "${nu%%:*}.crt" ] || missing=1; done
[ "$missing" = 0 ] && exit 0
rm -f ./*.crt ./*.key ./*.pem
openssl req -x509 -new -nodes -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
  -keyout ca.key -out ca.crt -days 3650 -subj "/CN=wagudesk stack CA"
for nu in $names; do
  n=${nu%%:*} uid=${nu#*:}
  openssl req -new -nodes -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
    -keyout "$n.key" -out "$n.csr" -subj "/CN=$n"
  printf 'subjectAltName=DNS:%s\nextendedKeyUsage=serverAuth\n' "$n" > ext.cnf
  openssl x509 -req -in "$n.csr" -CA ca.crt -CAkey ca.key -CAcreateserial \
    -out "$n.crt" -days 825 -extfile ext.cnf
  chown "$uid:$uid" "$n.key" && chmod 600 "$n.key" && chmod 644 "$n.crt"
  rm -f "$n.csr" ext.cnf
done
cat /etc/ssl/certs/ca-certificates.crt ca.crt > bundle.pem
rm -f ca.key ca.srl
chmod 644 ca.crt bundle.pem
