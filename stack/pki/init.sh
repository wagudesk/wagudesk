#!/bin/sh
# Once per customer stack: a private CA and Postgres's server cert (SAN
# "postgres"), in the `pki` volume. IronClaw verifies the Postgres cert
# (rustls), so the image's snakeoil cert is not enough.
set -eu
apk add --no-cache openssl >/dev/null
cd /pki
[ -e server.crt ] && exit 0
openssl req -x509 -new -nodes -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
  -keyout ca.key -out ca.crt -days 3650 -subj "/CN=wagudesk stack CA"
openssl req -new -nodes -newkey ec -pkeyopt ec_paramgen_curve:P-256 \
  -keyout server.key -out server.csr -subj "/CN=postgres"
printf 'subjectAltName=DNS:postgres\nextendedKeyUsage=serverAuth\n' > ext.cnf
openssl x509 -req -in server.csr -CA ca.crt -CAkey ca.key -CAcreateserial \
  -out server.crt -days 825 -extfile ext.cnf
cat /etc/ssl/certs/ca-certificates.crt ca.crt > bundle.pem
rm -f server.csr ext.cnf ca.key ca.srl   # no more certs signed after this
chown 999:999 server.key && chmod 600 server.key   # postgres's uid in the image
chmod 644 ca.crt server.crt bundle.pem
