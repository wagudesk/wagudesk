# 13 Integrations blocked until the operator provides accounts

Not testable on `qa` yet (see qa/ENV.md). Check only that the UI says clearly that they are not set up, then mark them blocked in the report:

- Telegram (#9): settings page without a token.
- MQTT (#25): « Appareils (MQTT) » block on « Connecteurs » without a broker.
- GitHub PRs (#15) and private repos (#1): no App installation for qa.
- Mail, accounting, DNS, procedures (#8): modules off.
