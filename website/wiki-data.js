window.VOS_WIKI = [
  {
    id: 'getting-started',
    tag: 'QUICK START',
    en: {
      title: '1. Getting Started & Onboarding',
      summary: 'Install VOS 4.0, register any Git/Rust/Python/TS/C++ repository in one command, and connect MCP clients with zero background daemons.',
      sections: [
        {
          heading: 'Install & Initialize',
          body: 'VOS ships as a single Rust binary backed by embedded SQLite + FTS5 at ~/.vos/vos.db (override with --db or VOS_DB).',
          code: 'curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh\n# Windows: irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex\nvos init /path/to/repo --name my-app --hooks\nvos watch my-app --interval-ms 1500'
        },
        {
          heading: 'Zero-Daemon MCP Configuration',
          body: 'Running `vos init` safely scaffolds `.mcp.json` and `.vscode/mcp.json` without overwriting existing entries. You can also wire `vos mcp` manually:',
          code: '{\n  "mcpServers": {\n    "vos": { "command": "vos", "args": ["mcp"] }\n  }\n}'
        }
      ]
    },
    ru: {
      title: '1. Быстрый старт и онбординг',
      summary: 'Установите VOS 4.0, проиндексируйте репозиторий одной командой и подключите MCP-клиентов без фоновых демонов.',
      sections: [
        {
          heading: 'Установка и инициализация',
          body: 'VOS поставляется как один Rust-бинарник с локальной БД SQLite + FTS5 в ~/.vos/vos.db (можно переопределить через --db или VOS_DB).',
          code: 'curl -fsSL https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.sh | sh\n# Windows: irm https://raw.githubusercontent.com/GLK-Dev/VOS/main/install/install.ps1 | iex\nvos init /path/to/repo --name my-app --hooks\nvos watch my-app --interval-ms 1500'
        },
        {
          heading: 'Настройка MCP без демонов',
          body: 'Команда `vos init` аккуратно добавляет конфиг в `.mcp.json` и `.vscode/mcp.json`, не стирая существующие серверы. Ручной конфиг:',
          code: '{\n  "mcpServers": {\n    "vos": { "command": "vos", "args": ["mcp"] }\n  }\n}'
        }
      ]
    }
  },
  {
    id: 'context-compiler',
    tag: 'V2.0 CORE',
    en: {
      title: '2. Token-Budgeted Context Compiler',
      summary: 'Compile an optimal prompt bundle strictly bounded by `--budget` tokens using a deterministic value-per-token knapsack solver.',
      sections: [
        {
          heading: 'How `vos pack` Scores & Packs Context',
          bullets: [
            'Workspace & Session Pulse: Git branch, dirty files, latest handoff, and return points.',
            'Active Leases & Verified Facts: collision warnings plus SHA-256 anchored invariants.',
            'Exact AST Symbol Slices: queries `symbols_fts` and slices exact function/struct spans.',
            '1-Hop Graph & Co-Change Neighbors: attaches related files without dumping whole repos.'
          ],
          code: 'vos pack my-app "refactor search ranking" --budget 2000 --raw\nvos pack my-app "fix auth token" --budget 6000 --json'
        }
      ]
    },
    ru: {
      title: '2. Компилятор контекста с бюджетом токенов',
      summary: 'Собирает идеальный контекст строго внутри `--budget` токенов с помощью детерминированной оптимизации «польза на токен».',
      sections: [
        {
          heading: 'Как работает `vos pack`',
          bullets: [
            'Пульс сессии и Git: текущая ветка, dirty-файлы, последний handoff и точки возврата.',
            'Аренды и факты: предупреждения о занятых областях и SHA-256 инварианты.',
            'Точные срезы AST: поиск по `symbols_fts` и извлечение конкретных функций/структур.',
            '1-hop соседи: прямые графовые зависимости и исторические co-change партнёры.'
          ],
          code: 'vos pack my-app "refactor search ranking" --budget 2000 --raw\nvos pack my-app "fix auth token" --budget 6000 --json'
        }
      ]
    }
  },
  {
    id: 'blast-guardrails',
    tag: 'V1.5 SAFETY',
    en: {
      title: '3. Pre-Flight Blast Simulator & Guardrails',
      summary: 'Inspect dependents, historical coupling, leases, affected tests, and enforce declarative layer rules before making risky edits.',
      sections: [
        {
          heading: 'Pre-Edit Safety Check & Minimal Tests',
          body: 'Run `vos preflight` or `vos affected-tests` targeting specific files (or omit targets to automatically inspect dirty Git files).',
          code: 'vos preflight my-app crates/core/src/lib.rs --json --compact\nvos affected-tests my-app crates/core/src/lib.rs\nvos guard my-app --strict'
        },
        {
          heading: 'Declarative `vos.rules.toml` Format',
          body: 'Guardrails inspect both code graph edges (RustMod, RustUse, CodeImport) and source import statements with zero extra dependencies:',
          code: '[[rule]]\nname = "cli-no-sqlite"\nfrom = "apps/vos-cli"\nforbid_import = ["rusqlite"]\nforbid_to = ["crates/vos-store/src/batch.rs"]\nreason = "CLI must stay free of direct SQLite queries"'
        }
      ]
    },
    ru: {
      title: '3. Pre-Flight симулятор и Guardrails',
      summary: 'Проверяйте зависимых, co-change связи, активные аренды, затронутые тесты и архитектурные границы до начала правок.',
      sections: [
        {
          heading: 'Проверка последствий и минимальных тестов',
          body: 'Запустите `vos preflight` или `vos affected-tests` для нужных файлов (без аргументов берутся текущие dirty-файлы из Git).',
          code: 'vos preflight my-app crates/core/src/lib.rs --json --compact\nvos affected-tests my-app crates/core/src/lib.rs\nvos guard my-app --strict'
        },
        {
          heading: 'Декларативные правила `vos.rules.toml`',
          body: 'Проверяются кодовые рёбра графа (RustMod, RustUse, CodeImport) и реальные импорты в исходниках:',
          code: '[[rule]]\nname = "cli-no-sqlite"\nfrom = "apps/vos-cli"\nforbid_import = ["rusqlite"]\nforbid_to = ["crates/vos-store/src/batch.rs"]\nreason = "CLI не должен обращаться к SQLite напрямую"'
        }
      ]
    }
  },
  {
    id: 'cognitive-bus',
    tag: 'V1.4 MEMORY',
    en: {
      title: '4. Multi-Agent Cognitive Bus',
      summary: 'Coordinate multiple coding agents or human sessions via hash-anchored facts, advisory leases, handoffs, and cross-project recall.',
      sections: [
        {
          heading: 'Self-Invalidating Facts (`facts_fts`)',
          body: 'Every file-bound fact records the file SHA-256 content hash. When re-indexing detects a file change, the fact automatically transitions to `[Stale]` until re-verified.',
          code: 'vos fact add "Non-work assets receive -40 rank penalty" --project my-app --file src/search.rs\nvos fact list --project my-app\nvos fact verify <fact_id>'
        },
        {
          heading: 'Area Leases, Handoffs & Global Recall',
          code: 'vos claim my-app crates/style --agent worker-1 --ttl-mins 45 --note "tokens"\nvos handoff my-app --from worker-1 --to worker-2 --summary "Updated tokens" --next "Run cargo test"\nvos release my-app --agent worker-1\nvos recall "deadlock"'
        }
      ]
    },
    ru: {
      title: '4. Когнитивная шина и координация агентов',
      summary: 'Координируйте работу нескольких агентов и сессий через hash-факты, временные аренды областей, handoff-записи и кросс-проектный поиск.',
      sections: [
        {
          heading: 'Самопроверяемые факты (`facts_fts`)',
          body: 'Факт запоминает SHA-256 хеш целевого файла. Как только код меняется при переиндексации, факт автоматически получает статус `[Stale]` до перепроверки.',
          code: 'vos fact add "Non-work assets receive -40 rank penalty" --project my-app --file src/search.rs\nvos fact list --project my-app\nvos fact verify <fact_id>'
        },
        {
          heading: 'Аренды областей, Handoff и Recall',
          code: 'vos claim my-app crates/style --agent worker-1 --ttl-mins 45 --note "tokens"\nvos handoff my-app --from worker-1 --to worker-2 --summary "Updated tokens" --next "Run cargo test"\nvos release my-app --agent worker-1\nvos recall "deadlock"'
        }
      ]
    }
  },
  {
    id: 'archaeology-symbols',
    tag: 'V1.3 AST & GIT',
    en: {
      title: '5. Decision Archaeology & AST Slicing',
      summary: 'Combine Git commit forensics, historical co-change ratios, doc mentions, and language-aware symbol slicing in milliseconds.',
      sections: [
        {
          heading: 'Temporal Coupling & Forensics',
          body: '`vos archaeology` scans Git history touching a file, computes co-change partners that shift together even without static imports, and surfaces doc links + work sessions.',
          code: 'vos archaeology src/search.rs --project my-app --limit 10\nvos why src/search.rs --project my-app'
        },
        {
          heading: 'Zero-Daemon Symbol Index (`symbols_fts`)',
          body: 'Extracts functions, structs, enums, traits, impls, classes, and Markdown headings across Rust, Python, TS/JS, C/C++, and Markdown.',
          code: 'vos symbols --project my-app "ranking"\nvos slice src/search.rs --project my-app --symbol score_hit\nvos slice src/search.rs --project my-app --lines 40-120'
        }
      ]
    },
    ru: {
      title: '5. Археология решений и AST-срезы',
      summary: 'Объединяйте историю Git-коммитов, статистику co-change, ссылки из документации и точные срезы символов без LSP-демонов.',
      sections: [
        {
          heading: 'Историческая связанность и расследование',
          body: '`vos archaeology` анализирует коммиты по файлу, находит скрытых co-change партнёров и связывает их с упоминаниями в доках и прошлыми сессиями.',
          code: 'vos archaeology src/search.rs --project my-app --limit 10\nvos why src/search.rs --project my-app'
        },
        {
          heading: 'Индекс символов `symbols_fts`',
          body: 'Парсит функции, структуры, трейты, классы и заголовки Markdown в Rust, Python, TS/JS, C/C++.',
          code: 'vos symbols --project my-app "ranking"\nvos slice src/search.rs --project my-app --symbol score_hit\nvos slice src/search.rs --project my-app --lines 40-120'
        }
      ]
    }
  },

  {
    id: 'calibration-hud',
    tag: 'V2.0 TELEMETRY',
    en: {
      title: '6. Self-Calibrating Recovery & Constellation HUD',
      summary: 'Adaptive recovery difficulty weights calibrated from your own session history plus an on-demand single-binary localhost Constellation HUD.',
      sections: [
        {
          heading: 'Empirical Recovery Calibration (`vos calibrate`)',
          body: 'When 3+ scored sessions exist in `work_sessions`, `vos calibrate` measures your false-alarm rate (predicted Hard, recovered quickly with high quality) and missed-difficulty rate, dynamically adjusting coverage, size, risk, open-question, and dirty-Git multipliers.',
          code: 'vos session start my-app --note "Fix parser"\nvos session stop my-app --quality 5 --note "Done"\nvos calibrate\nvos continue my-app --experimental'
        },
        {
          heading: 'On-Demand Constellation HUD (`vos ui`)',
          body: 'Launches an interactive SVG Constellation map on `127.0.0.1:4173` (or prints an instant terminal matrix via `--once`) and shuts down completely when closed — zero lingering daemon.',
          code: 'vos ui --once\nvos ui --port 4173'
        }
      ]
    },
    ru: {
      title: '6. Самокалибровка возврата и Constellation HUD',
      summary: 'Эмпирическая настройка весов сложности возврата по истории ваших сессий плюс однобинарный локальный Constellation HUD по требованию.',
      sections: [
        {
          heading: 'Автоматическая калибровка (`vos calibrate`)',
          body: 'Когда накоплено 3+ оценённые сессии в `work_sessions`, `vos calibrate` считает False Alarms и Missed Difficulty, корректируя веса покрытия, размера проекта, рисков и dirty Git.',
          code: 'vos session start my-app --note "Fix parser"\nvos session stop my-app --quality 5 --note "Done"\nvos calibrate\nvos continue my-app --experimental'
        },
        {
          heading: 'Constellation HUD (`vos ui`)',
          body: 'Поднимает локальный SVG-дашборд на `127.0.0.1:4173` (или матрицу в терминал по `--once`) с зумом до AST-символов и полностью закрывается при выходе — без фонового демона.',
          code: 'vos ui --once\nvos ui --port 4173'
        }
      ]
    }
  },
  {
    id: 'mcp-reference',
    tag: '46 MCP TOOLS · STDIO & HTTP',
    en: {
      title: '7. Complete 46-Tool MCP, Resources, Prompts & Streamable HTTP',
      summary: 'Run VOS MCP over newline-delimited stdio (`vos mcp`), zero-Rust `npx -y @glk-dev/vos-mcp`, or Streamable HTTP (`vos mcp --http 127.0.0.1:4174 --token <SECRET>`).',
      sections: [
        {
          heading: 'Exposed MCP Tools (46) & Core Profile (`--profile core`)',
          bullets: [
            'Context, RepoMap & ROI: `vos_init`, `vos_list_projects`, `vos_continue`, `vos_status`, `vos_pack`, `vos_repomap`, `vos_roi`, `vos_hud`, `vos_constellation`, `vos_calibrate`, `vos_discover`, `vos_utility`, `vos_skills`',
            'Search, tree-sitter AST & SCIP: `vos_search`, `vos_show`, `vos_why`, `vos_symbols`, `vos_slice`, `vos_callers`, `vos_scip_import`, `vos_archaeology`, `vos_related`, `vos_graph`, `vos_drift`',
            'Safety, Friction & Team Sync: `vos_preflight`, `vos_affected_tests`, `vos_guard`, `vos_fact`, `vos_friction`, `vos_ripple`, `vos_sync`, `vos_claim`, `vos_release`, `vos_handoff`, `vos_recall`',
            'Lifecycle & Analytics: `vos_index`, `vos_session_start`, `vos_session_stop`, `vos_coverage`, `vos_evolution`, `vos_changed_since`, `vos_snapshot`, `vos_tags`, `vos_tag`, `vos_untag`, `vos_doctor`',
            'MCP Resources & Prompts: `resources/list`, `resources/read` (`vos://projects`, `vos://project/<name>/repomap`) and `prompts/list`, `prompts/get` (`resume-project`, `safe-refactor`).'
          ],
          code: 'vos mcp --profile core\nvos mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"\nnpx -y @glk-dev/vos-mcp --profile core'
        }
      ]
    },
    ru: {
      title: '7. Справочник 46 MCP-инструментов, Resources, Prompts и Streamable HTTP',
      summary: 'Запускайте VOS MCP по stdio (`vos mcp`), через `npx -y @glk-dev/vos-mcp` или по Streamable HTTP (`vos mcp --http 127.0.0.1:4174 --token <SECRET>`).',
      sections: [
        {
          heading: 'Все 46 инструментов MCP и компактный профиль (`--profile core`)',
          bullets: [
            'Контекст, RepoMap и ROI: `vos_init`, `vos_list_projects`, `vos_continue`, `vos_status`, `vos_pack`, `vos_repomap`, `vos_roi`, `vos_hud`, `vos_constellation`, `vos_calibrate`, `vos_discover`, `vos_utility`, `vos_skills`',
            'Поиск, tree-sitter AST и SCIP: `vos_search`, `vos_show`, `vos_why`, `vos_symbols`, `vos_slice`, `vos_callers`, `vos_scip_import`, `vos_archaeology`, `vos_related`, `vos_graph`, `vos_drift`',
            'Безопасность, Friction и Git-синхронизация: `vos_preflight`, `vos_affected_tests`, `vos_guard`, `vos_fact`, `vos_friction`, `vos_ripple`, `vos_sync`, `vos_claim`, `vos_release`, `vos_handoff`, `vos_recall`',
            'Жизненный цикл и аудит: `vos_index`, `vos_session_start`, `vos_session_stop`, `vos_coverage`, `vos_evolution`, `vos_changed_since`, `vos_snapshot`, `vos_tags`, `vos_tag`, `vos_untag`, `vos_doctor`',
            'MCP Resources и Prompts: `resources/list`, `resources/read` (`vos://projects`, `vos://project/<name>/repomap`) и `prompts/list`, `prompts/get`.'
          ],
          code: 'vos mcp --profile core\nvos mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"\nnpx -y @glk-dev/vos-mcp --profile core'
        }
      ]
    }
  },
  {
    id: 'v3-innovations',
    tag: 'V3.0 DEEP DIVE',
    en: {
      title: '8. VOS 3.0 Innovations: KV-Cache, PageRank, AST Callers & Team Sync',
      summary: 'How VOS 3.0 maximizes LLM prompt-cache hits, ranks multi-language repositories via Personalized PageRank, traces symbol callers via tree-sitter/SCIP, and syncs memory over Git.',
      sections: [
        {
          heading: 'Prefix-Stable KV-Cache Context Packs & Token ROI',
          body: '`vos pack` deterministically places immutable architectural RepoMap entries and verified facts before `<!-- VOS_CACHE_BOUNDARY -->`, isolating volatile Git diffs and goal slices after the marker. `vos roi` tracks baseline vs emitted tokens across every call.',
          code: 'vos pack my-app "refactor auth middleware" --budget 2400\nvos roi --project my-app'
        },
        {
          heading: 'Personalized PageRank RepoMap, tree-sitter Callers & `.vos/memory.jsonl`',
          bullets: [
            '`vos repomap <project> [--focus <query>]`: power-iteration Personalized PageRank over the dependency graph with dirty-file and focus boosts.',
            '`vos callers <symbol>` & `vos index --scip <file.scip.json>`: native `tree-sitter` syntax-boundary chunking and call-graph extraction across Rust, TS/TSX, JS, Python, Go, and C/C++, plus compiler-exact SCIP import.',
            '`vos friction add` & `vos sync export|import`: SHA-256 anchored anti-repeat bug memory and Git-friendly `.vos/memory.jsonl` team synchronization.',
            'Opt-in `--features semantic`: embedded `sqlite-vec` 384-d hybrid Reciprocal Rank Fusion alongside FTS5 BM25.'
          ],
          code: 'vos repomap my-app --focus "jwt" --budget 1500\nvos callers verify_token --project my-app\nvos sync export my-app'
        }
      ]
    },
    ru: {
      title: '8. Инновации VOS 3.0: KV-Cache, PageRank, AST Callers и Git-синхронизация',
      summary: 'Как VOS 3.0 максимизирует попадания в KV-кэш LLM, ранжирует архитектуру через Personalized PageRank, строит граф вызовов через tree-sitter/SCIP и синхронизирует память команды в Git.',
      sections: [
        {
          heading: 'Префикс-стабильные пакеты `vos pack` и телеметрия `vos roi`',
          body: '`vos pack` детерминированно размещает архитектурный RepoMap и активные факты до маркера `<!-- VOS_CACHE_BOUNDARY -->`, а изменчивый Git diff и целевые срезы — после него. Команда `vos roi` считает реальную экономию токенов.',
          code: 'vos pack my-app "refactor auth middleware" --budget 2400\nvos roi --project my-app'
        },
        {
          heading: 'Personalized PageRank RepoMap, tree-sitter Callers и `.vos/memory.jsonl`',
          bullets: [
            '`vos repomap <project> [--focus <query>]`: Personalized PageRank по графу связей с приоритетом изменённых файлов и фокуса задачи.',
            '`vos callers <symbol>` и `vos index --scip <file.scip.json>`: нативный `tree-sitter` разбор AST и графа вызовов (Rust, TS/TSX, JS, Python, Go, C/C++) плюс точный импорт SCIP.',
            '`vos friction add` и `vos sync export|import`: память об ошибках/антипаттернах и синхронизация фактов/handoff через `.vos/memory.jsonl`.',
            'Опциональный флаг `--features semantic`: встроенный гибридный поиск `sqlite-vec` (384-d + Reciprocal Rank Fusion с FTS5 BM25).'
          ],
          code: 'vos repomap my-app --focus "jwt" --budget 1500\nvos callers verify_token --project my-app\nvos sync export my-app'
        }
      ]
    }
  },
  {
    id: 'v4-everywhere',
    tag: 'V4.0 EVERYWHERE',
    en: {
      title: '9. VOS 4.0 Everywhere: Stateless MCP, Agent Packs, IDE & Serverless Team Sync',
      summary: 'VOS 4.0 speaks MCP 2026-07-28, proves its ranking on a frozen gold suite, abstains instead of guessing, ships as agent packs, a Claude Code plugin and a VS Code extension, and merges team memory through Git with signed provenance.',
      sections: [
        {
          heading: 'Stateless MCP, MCP App HUD & Abstention',
          bullets: [
            'Stateless MCP 2026-07-28 over stdio and Streamable HTTP, with a fallback to the legacy `initialize` handshake for older clients.',
            '`vos_hud` links to the `ui://vos/constellation` MCP App: hosts that support MCP Apps render portfolio, token ROI and friction inline; other hosts get the same data as JSON.',
            'When nothing relevant is found, search and pack return `no_relevant_memory` instead of padding the context with weak matches.'
          ],
          code: 'vos mcp\nvos mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"'
        },
        {
          heading: 'Proof Harness & Frozen Gold Suite',
          body: '`vos benchmark gold` scores retrieval against `bench/gold/suite.yaml` (MRR, F1@5, recall@5, negative abstention), and CI fails if a change regresses it. A local embeddings experiment was measured against the same suite and not shipped, because it did not improve the results (see Results).',
          code: 'vos benchmark gold --suite bench/gold/suite.yaml --json'
        },
        {
          heading: 'Agent Packs, Claude Code Plugin & VS Code',
          bullets: [
            '`vos init <path> --agent claude,cursor,copilot,codex` writes the MCP config and agent instructions for each client.',
            '`vos plugin export --out ./vos-plugin` builds a distributable Claude Code plugin (MCP server, `vos hook` hooks and skills).',
            '`vos ide status <path> --json --compact` feeds the thin VS Code extension in `editors/vscode`: session, tokens saved and friction in the status bar, and `vos why` on hover.'
          ],
          code: 'vos init . --agent claude,cursor,copilot,codex\nvos plugin export --out ./vos-plugin --project my-app\nvos ide status . --json --compact'
        },
        {
          heading: 'Serverless Team Sync with Signed Provenance',
          body: '`vos sync setup` registers a Git merge driver for `.vos/memory.jsonl`. Concurrent edits merge deterministically (newest `updated_at` wins, archived records act as tombstones), so the result does not depend on merge order. Every record carries `prov: {signer, content_hash, sig?}`; `--sign` signs with `ssh-keygen -Y sign`, and `vos sync verify` checks hashes and signatures against an `allowed_signers` file.',
          code: 'vos sync setup my-app\nvos sync export my-app --sign\nvos sync verify my-app --allowed-signers .vos/allowed_signers'
        }
      ]
    },
    ru: {
      title: '9. VOS 4.0 Everywhere: stateless MCP, агенты, IDE и командная синхронизация без сервера',
      summary: 'VOS 4.0 поддерживает MCP 2026-07-28, доказывает качество ранжирования на замороженном gold-наборе, честно отказывается вместо угадывания, поставляется как набор агентов, плагин Claude Code и расширение VS Code, а память команды сливается через Git с подписью авторства.',
      sections: [
        {
          heading: 'Stateless MCP, HUD как MCP App и честный отказ',
          bullets: [
            'Stateless MCP 2026-07-28 по stdio и Streamable HTTP с поддержкой старого handshake `initialize` для прежних клиентов.',
            '`vos_hud` ссылается на MCP App `ui://vos/constellation`: хосты с поддержкой MCP Apps показывают портфель, ROI токенов и friction прямо в чате, остальные получают те же данные в JSON.',
            'Если ничего релевантного нет, поиск и pack возвращают `no_relevant_memory`, а не забивают контекст слабыми совпадениями.'
          ],
          code: 'vos mcp\nvos mcp --http 127.0.0.1:4174 --token "$VOS_MCP_TOKEN"'
        },
        {
          heading: 'Доказательный бенчмарк и замороженный gold-набор',
          body: '`vos benchmark gold` оценивает поиск по `bench/gold/suite.yaml` (MRR, F1@5, recall@5, отказ на негативных запросах), и CI падает при регрессии. Эксперимент с локальными эмбеддингами проверен на том же наборе и не включён, потому что не улучшил результат (см. Results).',
          code: 'vos benchmark gold --suite bench/gold/suite.yaml --json'
        },
        {
          heading: 'Агенты, плагин Claude Code и VS Code',
          bullets: [
            '`vos init <path> --agent claude,cursor,copilot,codex` создаёт MCP-конфиг и инструкции для каждого клиента.',
            '`vos plugin export --out ./vos-plugin` собирает плагин Claude Code (MCP-сервер, хуки `vos hook` и скиллы).',
            '`vos ide status <path> --json --compact` питает тонкое расширение VS Code в `editors/vscode`: сессия, сэкономленные токены и friction в строке состояния, `vos why` при наведении.'
          ],
          code: 'vos init . --agent claude,cursor,copilot,codex\nvos plugin export --out ./vos-plugin --project my-app\nvos ide status . --json --compact'
        },
        {
          heading: 'Командная синхронизация без сервера с подписью',
          body: '`vos sync setup` регистрирует Git merge driver для `.vos/memory.jsonl`. Параллельные правки сливаются детерминированно (побеждает новейший `updated_at`, архивные записи работают как надгробия), поэтому результат не зависит от порядка слияния. Каждая запись несёт `prov: {signer, content_hash, sig?}`; `--sign` подписывает через `ssh-keygen -Y sign`, а `vos sync verify` проверяет хеши и подписи по файлу `allowed_signers`.',
          code: 'vos sync setup my-app\nvos sync export my-app --sign\nvos sync verify my-app --allowed-signers .vos/allowed_signers'
        }
      ]
    }
  },
  {
    id: 'architecture',
    tag: 'ARCHITECTURE & GUIL-1.0',
    en: {
      title: '10. Crate Boundaries, Storage & GUIL-1.0',
      summary: 'Strict separation between pure models, SQLite/FTS5 storage, filesystem indexer, MCP server, and CLI interface — verified by `vos guard`.',
      sections: [
        {
          heading: 'Five Workspace Crates',
          bullets: [
            '`crates/vos-core`: shared domain models, compact JSON projections, path/hash utilities (0 store/indexer deps).',
            '`crates/vos-store`: SQLite migrations `0001..0010`, FTS5 (`objects_fts`, `chunks_fts`, `symbols_fts`, `facts_fts`), compiler, guard, calibration, HUD.',
            '`crates/vos-indexer`: idempotent walker, multi-language relation/symbol extractors, `vos init`, foreground `vos watch`.',
            '`crates/vos-mcp`: stateless stdio & Streamable HTTP JSON-RPC 2.0 MCP server (46 tools, Resources, Prompts, MCP App HUD, `--profile core`).',
            '`apps/vos-cli`: thin CLI + single-binary `vos ui` server.'
          ],
          code: 'cargo clippy --workspace --all-targets -- -D warnings\ncargo test --workspace\nvos guard vos --strict'
        },
        {
          heading: 'License (GUIL-1.0)',
          body: 'VOS (Velocity Orientation System) is authored by Vitaly Golik (GLK-Dev) and licensed under GLK-Dev Universal Innovation License v1.0 (GUIL-1.0). Free for personal, academic, open-source, and small-team use; clear commercial terms for larger organizations.'
        }
      ]
    },
    ru: {
      title: '10. Архитектура крейтов и лицензия GUIL-1.0',
      summary: 'Строгое разделение слоёв между моделями, SQLite/FTS5-хранилищем, индексатором, MCP и CLI — проверяется командой `vos guard`.',
      sections: [
        {
          heading: 'Пять крейтов workspace',
          bullets: [
            '`crates/vos-core`: модели, компактные JSON-проекции, утилиты путей/хешей (без зависимости от БД).',
            '`crates/vos-store`: миграции `0001..0010`, FTS5 (`objects_fts`, `chunks_fts`, `symbols_fts`, `facts_fts`), компилятор, guard, калибровка, HUD.',
            '`crates/vos-indexer`: идемпотентный сканер, парсеры связей и AST-символов, `vos init`, `vos watch`.',
            '`crates/vos-mcp`: stateless stdio JSON-RPC 2.0 сервер.',
            '`apps/vos-cli`: тонкий CLI и встроенный сервер `vos ui`.'
          ],
          code: 'cargo clippy --workspace --all-targets -- -D warnings\ncargo test --workspace\nvos guard vos --strict'
        },
        {
          heading: 'Лицензия (GUIL-1.0)',
          body: 'Автор VOS — Виталий Голик (GLK-Dev). Проект распространяется под лицензией GUIL-1.0: бесплатно для личного, образовательного, open-source и малого командного использования.'
        }
      ]
    }
  }
];
