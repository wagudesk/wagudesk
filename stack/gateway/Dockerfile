# Caddy with replace-response (boot script and branding in the WebUI's page).
FROM caddy:2-builder-alpine AS build
RUN xcaddy build --with github.com/caddyserver/replace-response

FROM caddy:2-alpine
COPY --from=build /usr/bin/caddy /usr/bin/caddy
# Branding of the WebUI (theme, icons, manifest): served at /__wgd/brand/.
COPY brand /srv/wgd-brand
