# Caddy with replace-response (to add the boot script to the WebUI's page).
FROM caddy:2-builder-alpine AS build
RUN xcaddy build --with github.com/caddyserver/replace-response

FROM caddy:2-alpine
COPY --from=build /usr/bin/caddy /usr/bin/caddy
