# 09 Models, skills, connectors

Refs: issues #16 (model per task, fallback), #17 (skills catalogue, SKILL.md import), #6 (skill suggestion), #13 (connectors, MCP); docs/PROJECT.md « Connectors », « Catalogue of skills ».

- [ ] Choose a model for a task; it is used (shown in the task/trajectory).
- [ ] Fallback model (`wgd team qa set --llm-fallback` is operator-side: only check what the UI says).
- [ ] Skills: browse the catalogue, enable one, it is used; import a SKILL.md (valid, invalid, huge, with a secret).
- [ ] After a successful multi-step task, a skill suggestion (#6) appears; accept/edit/refuse.
- [ ] Connectors page (admin): list, add an MCP connector (a public test MCP or a bad URL → clear error), member sees but cannot change.
