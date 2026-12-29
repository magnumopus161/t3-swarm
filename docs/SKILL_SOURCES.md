# External skill sources for the t3-swarm skills catalog

Surveyed 2026-12-29. Nothing was imported or executed. This is a shortlist for review, not an approval.

## Method and limits

- Repositories were found with `gh search repos` and web search. Stars and "updated" (last push) are as of the survey date.
- Each pinned SHA is the default-branch head at survey time. Licences were read from the files at that SHA, not only from GitHub's licence badge.
- Risk notes come from a static pattern scan (pipe-to-shell installers, prompt-injection-like phrases, permission-bypass flags, hidden Unicode, remote installs, credential names, telemetry, order placement) plus a manual look at some of the hits. Files over 200 KB were skipped. **This is not a security audit.** Most skill bodies and scripts were not read line by line.
- "Net" below means scripts containing HTTP client or `curl`/`wget` calls.
- "Recommend" means the licence is MIT, Apache-2.0, BSD or CC-BY and nothing in the scan ruled it out. Every imported skill still needs a read-through.

### Import constraints found in t3-swarm

- `crates/t3-swarm-core/src/skill_harvester.rs` keeps the first **64,000 characters** of a local `SKILL.md` and ignores `references/` and `scripts/`, so skills that depend on those files arrive incomplete. Character-count notes below compare against the earlier 4,000 limit.
- The harvester reads only `<root>/<name>/SKILL.md`. It does not read `references/`, `scripts/` or nested folders, so nested layouts need flattening.
- Harvested local skills get domain `local` and no recommended role. The role mapping below has to be set at import, for example with `swarm_skill_upsert`.
- Profiles for these fields were added after this survey. "New:" marks roles that did not exist when it was written.

## Recommended sources

| Repo | Pinned SHA | Licence (file checked) | Stars / updated |
|---|---|---|---|
| [anthropics/skills](https://github.com/anthropics/skills) | `719bc4d770751e89b8937629f83a2f87bcdef070` | Apache-2.0, per-skill `LICENSE.txt` (no root file) | 213258 / 2026-12-22 |
| [anthropics/knowledge-work-plugins](https://github.com/anthropics/knowledge-work-plugins) | `cda82fc853026cda5cfac488ea6d931cf5c89859` | Apache-2.0 root; a few partner folders MIT | 38753 / 2026-12-18 |
| [anthropics/financial-services](https://github.com/anthropics/financial-services) | `18162e3e891fc005e5e44523e392e73a1a202da8` | Apache-2.0 | 42349 / 2026-11-30 |
| [anthropics/claude-for-legal](https://github.com/anthropics/claude-for-legal) | `4a6c651889c97cc9140580363c73e0eb17379c2b` | Apache-2.0 | 10355 / 2026-12-28 |
| [obra/superpowers](https://github.com/obra/superpowers) | `522986dabe61efd8bee711a6ffe30df679cf6195` | MIT | 345186 / 2026-12-25 |
| [addyosmani/agent-skills](https://github.com/addyosmani/agent-skills) | `702dac3bb2282d8c88c003acb15070e21331cd08` | MIT | 127254 / 2026-12-23 |
| [wshobson/agents](https://github.com/wshobson/agents) | `6bd882757248cbe78282d8625b61fec169bf3045` | MIT | 44228 / 2026-12-28 |
| [pbakaus/impeccable](https://github.com/pbakaus/impeccable) | `627cccb231eb9d83bd38ef8bcdbbae0fca7d3048` | Apache-2.0 | 132321 / 2026-12-29 |
| [nextlevelbuilder/ui-ux-pro-max-skill](https://github.com/nextlevelbuilder/ui-ux-pro-max-skill) | `c5bf3c9af7498dd38ffc0cf74b3c244208d42ea6` | MIT (some bundled parts Apache-2.0) | 175047 / 2026-12-29 |
| [bregman-arie/devops-sre-skills](https://github.com/bregman-arie/devops-sre-skills) | `94d5acb9816a15c30523da85a74bbfe87a978679` | Apache-2.0 | 30 / 2026-03-20 |
| [nik-kale/sre-skills](https://github.com/nik-kale/sre-skills) | `aafbaf0123521c32cd2226b98b6aac11884fdfab` | MIT | 14 / 2026-01-30 |
| [anyshift-io/sre-skills](https://github.com/anyshift-io/sre-skills) | `3e8ea24ed0088ef569418cf1f475470efa685440` | Apache-2.0 | 17 / 2026-10-28 |
| [mawero83/google-sre-skills](https://github.com/mawero83/google-sre-skills) | `9a45c247912f12110976e3250b6906267800d8b4` | MIT plus a non-affiliation notice (GitHub shows "other") | 164 / 2026-12-03 |
| [Timonwa/technical-writing-skills](https://github.com/Timonwa/technical-writing-skills) | `f1f7c561ac56270a7c55136dc9c1edb98dea6759` | MIT | 3 / 2026-12-22 |
| [blader/humanizer](https://github.com/blader/humanizer) | `897c4c2d4ba6af94e842382c0a1df9fea419e121` | MIT | 85474 / 2026-12-28 |
| [mleswell-ai/research-synthesis-skill](https://github.com/mleswell-ai/research-synthesis-skill) | `6146fb2b8e7e2c31527aadfa27710cd0074ef189` | MIT | 1 / 2026-12-10 |
| [K-Dense-AI/scientific-agent-skills](https://github.com/K-Dense-AI/scientific-agent-skills) | `cf1d86a151032053f89089b79f24642240b754cb` | MIT root, **per-skill licences differ** | 62068 / 2026-12-28 |
| [Orchestra-Research/AI-Research-SKILLs](https://github.com/Orchestra-Research/AI-Research-SKILLs) | `773a52944ba4747a18bd4ae9ade53fff041adcbc` | MIT | 15512 / 2026-10-11 |
| [huggingface/skills](https://github.com/huggingface/skills) | `a36995947892afcd42e27f168c9d9962f54ff273` | Apache-2.0 | 11584 / 2026-12-17 |
| [asgard-ai-platform/skills](https://github.com/asgard-ai-platform/skills) | `4e7f4f8e389847757a5a4236c2f1ed9813359179` | MIT | 253 / 2026-06-06 |
| [hanlulong/econ-writing-skill](https://github.com/hanlulong/econ-writing-skill) | `f2bf7a22c5e3b37921a5e6c73bd1fb380a5e00e8` | MIT | 816 / 2026-07-20 |
| [xiaomihu1992/econometrics-skill](https://github.com/xiaomihu1992/econometrics-skill) | `f2cd97678e56cf8606a30f3e54dfe35365d31126` | MIT | 47 / 2026-04-17 |
| [himself65/finance-skills](https://github.com/himself65/finance-skills) | `f318f0d19a953b8633db383c7002b359efce02a0` | MIT | 3758 / 2026-12-26 |
| [tradermonty/claude-trading-skills](https://github.com/tradermonty/claude-trading-skills) | `bb99b25cc901c7cdfbe4e4b42fd1929903c86119` | MIT | 11373 / 2026-12-29 |
| [JoelLewis/finance_skills](https://github.com/JoelLewis/finance_skills) | `90a62e205583062044697ad83d97fca1b12ad9b8` | MIT | 317 / 2026-12-25 |
| [PositiveLoss/math-skills](https://github.com/PositiveLoss/math-skills) | `925dfb65ecc5bd4f218f367fd85deb9846ba1b04` | MIT | 5 / 2026-10-10 |
| [cameronfreer/lean4-skills](https://github.com/cameronfreer/lean4-skills) | `3f913c66251b8712bb58e6ce83a453fa96e3f94f` | MIT | 531 / 2026-11-08 |
| [Walsworth-Group/physkit](https://github.com/Walsworth-Group/physkit) | `769171eab0e192002846aedd6b268b602ab82ef3` | MIT (bundled REVTeX files keep their own) | 10 / 2026-10-14 |
| [GPTomics/bioSkills](https://github.com/GPTomics/bioSkills) | `d91ed3d563019e649dc854c56ccd62551359488a` | MIT | 1260 / 2026-08-15, **archived** |
| [google-deepmind/science-skills](https://github.com/google-deepmind/science-skills) | `370f8f33e5bb27dffe8289ea9bdec436686613ce` | Apache-2.0 | 3910 / 2026-11-10 |
| [silico-quantum/quantum-chem-skills](https://github.com/silico-quantum/quantum-chem-skills) | `d53ba0e11abe94bd13bcf995e906f71cf6ec4d41` | MIT | 5 / 2026-08-09 |
| [Lancifonins/chem-skills](https://github.com/Lancifonins/chem-skills) | `a3c34ac64d38f7196ec3b6dcc71844c48dd65729` | MIT | 8 / 2026-11-16 |
| [SteadfastAsArt/geoscience-skills](https://github.com/SteadfastAsArt/geoscience-skills) | `81c17ba244debed880342cdebd2b5eb46deba8f8` | MIT (test fixtures carry other licences) | 112 / 2026-12-20 |
| [NVIDIA/earth2studio](https://github.com/NVIDIA/earth2studio) | `92fc6a544c4e9983d7d21e3a8ef16d0a73e83a05` | Apache-2.0 | 1300 / 2026-12-21 |
| [uw-ssec/savvy](https://github.com/uw-ssec/savvy) | `f9b1d0e1bf2f60431662abc695bb2763601c2bee` | BSD-3-Clause root; some plugins MIT | 33 / 2026-12-14 |
| [better-isms/grcskills](https://github.com/better-isms/grcskills) | `ee3c95a09143dca0d67d55d16da1f08f74fcb9ec` | MIT | 68 / 2026-12-02 |
| [goSprinto/compliance-skills](https://github.com/goSprinto/compliance-skills) | `0594a9efdb0cca6031724e87bf843b70e8813ac6` | MIT | 136 / 2026-05-26 |
| [product-on-purpose/pm-skills](https://github.com/product-on-purpose/pm-skills) | `aef06920755264927775ebe3524e5d40d3454223` | Apache-2.0 | 895 / 2026-12-29 |

## By field

Paths are relative to the repo root at the pinned SHA.

### UI/UX design (role: `profile-frontend-ui`)

| Skill paths | Risk notes |
|---|---|
| `anthropics/skills`: `skills/frontend-design`, `skills/web-artifacts-builder`, `skills/webapp-testing` | Scripts in the last two; read before use. Low concern for `frontend-design`. |
| `anthropics/knowledge-work-plugins`: `design/skills/accessibility-review`, `design/skills/design-critique`, `design/skills/design-system`, `design/skills/ux-copy` | Plugins ship MCP connector configs. Take the `SKILL.md` only. |
| `addyosmani/agent-skills`: `skills/frontend-ui-engineering`, `skills/accessibility-engineering` | Repo has hooks and commands; skip them. |
| `pbakaus/impeccable`: `plugin/skills/impeccable` | 521 script files repo-wide (68 net), hooks, many `npx` installs, telemetry mentions. High review cost. |
| `nextlevelbuilder/ui-ux-pro-max-skill`: `.claude/skills/ui-ux-pro-max`, `.claude/skills/design-system` | Python search scripts plus CSV data; one hook or MCP config. Not usable as text only. |
| `wshobson/agents`: `plugins/ui-design/skills/*`, `plugins/accessibility-compliance/skills/wcag-audit-patterns` | Mostly prose. |

### Debugging and SRE (roles: `profile-devops-ci`, `profile-qa-e2e`)

| Skill paths | Risk notes |
|---|---|
| `obra/superpowers`: `skills/systematic-debugging`, `skills/verification-before-completion` | Skip the repo's hooks. Its tests use permission-bypass flags. |
| `addyosmani/agent-skills`: `skills/debugging-and-error-recovery`, `skills/observability-and-instrumentation` | As above. |
| `bregman-arie/devops-sre-skills`: `skills/kubernetes/*`, `skills/observability/*`, `skills/incident/sev1-first-15-minutes` | All under 4000 characters, so they fit the current harvester. Runbooks run cluster and cloud CLI commands; check that each stays read-only. |
| `nik-kale/sre-skills`: `skills/incident-response`, `skills/production-readiness`, `skills/runbook-creator` | No scripts. Small project. |
| `anyshift-io/sre-skills`: `skills/kubectl-investigator` | Eval scripts call model APIs with keys. Import the skill, not `tests/`. |
| `mawero83/google-sre-skills`: the SLO and incident skills | No scripts. Says it is not affiliated with Google; keep that notice. |
| `wshobson/agents`: `plugins/incident-response/skills/*`, `plugins/observability-monitoring/skills/*` | Mostly prose. |

### Technical writing (role: `profile-content-strategist`)

| Skill paths | Risk notes |
|---|---|
| `Timonwa/technical-writing-skills`: `plugins/tw/skills/*` (for example `plugins/tw/skills/developer-docs`, `plugins/tw/skills/readmes`, `plugins/tw/skills/release-notes`, `plugins/tw/skills/docs-review`) | One script. Small project, so judge quality by reading. |
| `anthropics/knowledge-work-plugins`: `engineering/skills/documentation` | No notable hits. |
| `blader/humanizer`: repo's `SKILL.md` files | No scripts. |
| `hanlulong/econ-writing-skill`: `skills/econ-write` | Economics papers. Its installer uses pipe-to-shell; do not run it. |

### Research synthesis (roles: `profile-fact-checker`, `profile-business-analyst`)

| Skill paths | Risk notes |
|---|---|
| `mleswell-ai/research-synthesis-skill`: `skills/research-synthesis` | 9 scripts (1 net). New, 1 star. |
| `K-Dense-AI/scientific-agent-skills`: `skills/literature-review`, `skills/scholar-evaluation`, `skills/scientific-critical-thinking` (MIT) | The first two bundle scripts. |
| `anthropics/knowledge-work-plugins`: `design/skills/research-synthesis`, `product-management/skills/synthesize-research` | User research, not literature research. |

### Data and ML (role: New: data/ML engineer; `profile-db-perf` for SQL)

| Skill paths | Risk notes |
|---|---|
| `anthropics/knowledge-work-plugins`: `data/skills/{statistical-analysis,validate-data,explore-data,sql-queries,data-visualization}` | No notable hits. |
| `Orchestra-Research/AI-Research-SKILLs`: `03-fine-tuning/*`, `11-evaluation/*`, `15-rag/*` | Library how-tos with `pip install` and API key names; two references use pipe-to-shell. Versions may be stale. |
| `huggingface/skills`: `skills/huggingface-datasets`, `skills/trl-training`, `skills/train-sentence-transformers` | Can launch paid cloud jobs and uses tokens. Pipe-to-shell in some references. |
| `K-Dense-AI/scientific-agent-skills`: `skills/scikit-learn`, `skills/statsmodels` (BSD-3), `skills/exploratory-data-analysis`, `skills/statistical-power` (MIT) | Bundled scripts. |

### Economics (role: New: economist; else `profile-business-analyst`)

**Weak field.** No widely adopted, deep collection was found.

| Skill paths | Risk notes |
|---|---|
| `asgard-ai-platform/skills`: `econ-supply-demand`, `econ-game-theory`, `econ-market-structure`, `econ-business-cycle`, `econ-macro-indicators` | Broad, generic primers (314 skills in one repo). Check accuracy. |
| `xiaomihu1992/econometrics-skill`: root `SKILL.md` | 12 scripts, no network hits. Partly Chinese. |

Also seen: [meleantonio/awesome-econ-ai-stuff](https://github.com/meleantonio/awesome-econ-ai-stuff) (`dd890d51c789fb8f8e316a2d7e4ed5d4bd793c50`, 708 stars, 2026-11-13) has useful `_skills/analysis/*` skills under **CC0-1.0**. CC0 is permissive but is not on the MIT/Apache/BSD/CC-BY list, so it needs a decision.

### Finance and stock analysis (roles: `profile-quant-analyst`, `profile-risk-officer`)

| Skill paths | Risk notes |
|---|---|
| `anthropics/financial-services`: `plugins/vertical-plugins/equity-research/skills/*`, `plugins/vertical-plugins/financial-analysis/skills/{dcf-model,comps-analysis,3-statement-model}` | Best-maintained option. Some workflows expect paid data connectors. |
| `tradermonty/claude-trading-skills`: `skills/{position-sizer,drawdown-circuit-breaker,backtest-expert,lookahead-bias-tester,pre-trade-discipline-gate}` | Very large (2227 scripts, 257 net) and many API key names. Pick single skills. |
| `himself65/finance-skills`: `plugins/market-analysis/skills/*` | Data fetched by scripts and third-party CLIs. **Exclude** `plugins/social-readers/*`: they read private social accounts, and `telegram-reader` pipes a remote installer into `sudo bash`. |
| `JoelLewis/finance_skills`: `plugins/compliance/skills/*`, `plugins/advisory-practice/skills/*` | No network scripts. US advisory focus. |

No import should let an agent place orders. Keep the `profile-risk-officer` human-approval rule.

### Mathematics (roles: `profile-math-researcher`, `profile-prover`)

| Skill paths | Risk notes |
|---|---|
| `PositiveLoss/math-skills`: for example `construct-math-proofs`, `find-math-counterexamples`, `formalize-math-proofs`, `compute-with-sympy`, `prove-with-lean4` (folders at the repo root or as listed by the tree) | 160 of 162 are under 4000 characters, the best fit for the harvester. No network scripts. Only 5 stars. |
| `cameronfreer/lean4-skills`: `plugins/lean4/skills/lean4` | 110 scripts, hooks or MCP config. Needs a Lean toolchain. |

### Physics (role: New: physics researcher; `profile-math-researcher` for derivations)

| Skill paths | Risk notes |
|---|---|
| `Walsworth-Group/physkit`: `skills/{dimensional-analysis,derive,assumption-audit,experiment-design,model-selection}` | `skills/new-campaign` and campaign templates use permission-bypass settings. **Exclude** the campaign loop skills. |
| `K-Dense-AI/scientific-agent-skills`: `skills/astropy` (BSD-3), `skills/qutip`, `skills/fluidsim` (MIT), `skills/pennylane` (Apache-2.0) | Library how-tos, not physics method. |

### Biology and bioinformatics (role: New: bioinformatician)

| Skill paths | Risk notes |
|---|---|
| `GPTomics/bioSkills`: `single-cell/*`, `variant-calling/*`, `differential-expression/*`, `sequence-io/*`, `structural-biology/*` | **Archived**, so no fixes will come. Many install commands; some workflow guides use pipe-to-shell. |
| `google-deepmind/science-skills`: `skills/{uniprot_database,pdb_database,ensembl_database,pubmed_database,clinvar_database}` | Scripts send queries to external databases, each with its own terms. `skills/uv` installs through pipe-to-shell; do not import it blindly. |
| `K-Dense-AI/scientific-agent-skills`: `skills/pysam`, `skills/pydeseq2` (MIT), `skills/scanpy` (BSD-3) | Do **not** take `skills/biopython` (Biopython licence, not on the allowed list). |

Clinical and pathogen skills in these repos need their own policy review.

### Chemistry (role: New: chemist)

| Skill paths | Risk notes |
|---|---|
| `K-Dense-AI/scientific-agent-skills`: `skills/rdkit` (BSD-3), `skills/datamol` (Apache-2.0), `skills/pymatgen`, `skills/cantera`, `skills/molecular-dynamics`, `skills/uncertainty-and-units` (MIT) | Bundled scripts in some. |
| `silico-quantum/quantum-chem-skills`: `pyscf`, `rdkit-chemistry`, `gaussian`, `multiwfn`, `xtb-cluster-md` | 48 scripts, small project. Gaussian and other tools have their own licences. |
| `Lancifonins/chem-skills`: `chem-tools`, `cdx-tools` | 8 scripts with network calls to compound databases. |
| `GPTomics/bioSkills`: `chemoinformatics/*` | Archived. |

Synthesis planning (`retrosynthesis`, `reaction-enumeration`, generative design) should not be imported without a safety decision.

### Climate and earth science (role: New: earth scientist)

Geoscience is reasonably covered. **Climate science proper is weak**: no broad, well-adopted climate research collection was found.

| Skill paths | Risk notes |
|---|---|
| `SteadfastAsArt/geoscience-skills`: `xarray`, `pyleoclim`, `obspy`, `workflows/climate-analysis` | MIT, few network scripts. |
| `NVIDIA/earth2studio`: `skills/earth2studio-data-fetch`, `skills/earth2studio-deterministic-forecast`, `skills/earth2studio-discover` | AI weather forecasting for one framework. Needs GPU and downloads data and models. |
| `uw-ssec/savvy`: `plugins/scientific-domain-applications/skills/xarray-for-multidimensional-data` | Repo has pipe-to-shell in setup and docs; take the skill only. |
| `K-Dense-AI/scientific-agent-skills`: `skills/geomaster`, `skills/marine-carbonate-chemistry` (MIT) | One script each. |

Also seen: [robindierckx/open-climate-skills](https://github.com/robindierckx/open-climate-skills) (`bd1306031c50ba558ee89d8fda9205824d005bb5`, MIT, 0 stars) covers emissions accounting only.

### Law and compliance (role: New: legal/compliance reviewer)

Outputs are not legal advice. Keep a human sign-off.

| Skill paths | Risk notes |
|---|---|
| `anthropics/claude-for-legal`: `commercial-legal/skills/{review,nda-review,saas-msa-review}`, `privacy-legal/skills/{dpa-review,pia-generation,reg-gap-analysis}` | Best option. US-leaning. Many skills depend on plugin setup steps (`cold-start-interview`) and MCP connectors, so they need adapting. |
| `anthropics/knowledge-work-plugins`: `legal/skills/{compliance-check,legal-risk-assessment,review-contract}` | Smaller and easier to port. |
| `better-isms/grcskills`: `skills/tristan-roth/*` | 25 scripts (2 net). Scan hits are in its own review and test tooling. |
| `goSprinto/compliance-skills`: `gdpr-compliance-checker`, `pii-detector` | No scripts. Vendor-authored. |

### Business strategy and operations (roles: `profile-product-owner`, `profile-business-analyst`, `profile-brainstormer`)

| Skill paths | Risk notes |
|---|---|
| `anthropics/knowledge-work-plugins`: `operations/skills/{process-optimization,risk-assessment,capacity-plan,runbook}`, `product-management/skills/{competitive-brief,write-spec,roadmap-update}` | Ignore the MCP configs. |
| `product-on-purpose/pm-skills`: `skills/define-*`, `skills/deliver-*` | 142 scripts and hooks are repo tooling; take skill folders only. |
| `wshobson/agents`: `plugins/startup-business-analyst/skills/*` | Mostly prose. |
| `asgard-ai-platform/skills`: `biz-*` | Generic framework primers. |

## Do not import

| Repo | Pinned SHA | Why |
|---|---|---|
| [trailofbits/skills](https://github.com/trailofbits/skills) | `c8b882174a4a67ef0ff56ea9eb1f02fd62e764e5` | CC-BY-SA-4.0 (share-alike). |
| [vercel-labs/agent-skills](https://github.com/vercel-labs/agent-skills) | `18e8440f8e9eebe072fe1617bf19af957e942a97` | **No LICENSE file**. README and some frontmatter say MIT; ask upstream first. |
| [deanpeters/Product-Manager-Skills](https://github.com/deanpeters/Product-Manager-Skills) | `222e27f4101d38146583874a92720593679dd809` | CC BY-NC-SA 4.0 (non-commercial). |
| [lawve-ai/awesome-legal-skills](https://github.com/lawve-ai/awesome-legal-skills) | `26ccd97a1342fb6c6557a3410ee82f2c3e05b880` | Root is CC BY-NC-ND 4.0. |
| [ThomasMoreAI/legal-skills-open](https://github.com/ThomasMoreAI/legal-skills-open) | `43e01b0ac42df84e550a3e54219fb33106bdc246` | Apache-2.0 root, but about 18,000 aggregated skills with unchecked provenance. Not scanned. |
| K-Dense `skills/bioservices`, `cobrapy`, `etetoolkit` | (K-Dense SHA above) | GPL. |
| K-Dense `skills/deepspot-m`, `what-if-oracle` | same | Non-commercial. |
| K-Dense `skills/rowan` | same | Proprietary service. |
| K-Dense `skills/glycoengineering`, `phylogenetics`, `primekg`, and others with empty or URL-only licence fields (for example `matplotlib`, `polars`, `sympy`, `pyhealth`) | same | Licence unclear; verify each before any use. |

## Not reviewed

Found but not fetched or scanned, so no recommendation either way: `alirezarezvani/claude-skills` (MIT per GitHub, `40b19f35dbeb989f87fae219f700cbc7af635a61`, 502 skills), `wentorai/research-plugins` (MIT per GitHub, `bf44b3cd617fa94c8a1b254c5d1987142ca3d631`), `brycewang-stanford/Auto-Empirical-Research-Skills` (aggregator, licence unclear), `LLMQuant/skills` (MIT per GitHub).

Scanned but not recommended: `HKUDS/Vibe-Trading` (MIT, `5e3d68f727fe5c84395b0dfc94c0033f81da1baa`): 87 skills inside a trading application with about 140 files matching order placement, some bundled data under separate terms. Also `prasad42/physics-skills`, `Leonxlnx/taste-skill`, `SpideyHp27/quant-econometrics-skills`, `meleantonio` (CC0, see Economics): other sources above cover the same ground with less risk or more depth.

## Scan hits on injection-like text

The phrases matched in `claude-for-legal` (`skills-qa`), K-Dense (`markitdown` security notes), `anthropics/life-sciences` and Orchestra (`prompt-guard`) are quoted examples or defensive guidance when read in context. Hits in test files and safety tooling elsewhere were not all opened. Treat every imported skill as untrusted text: review it, pin the SHA, and do not let an import run install commands.

## Gaps, plainly

- **Economics:** no strong source. Write an in-house profile and borrow a few econometrics skills.
- **Climate science:** no strong source; only tool-specific and geoscience skills.
- **Physics:** no strong source for physics reasoning; physkit is small, the rest are library how-tos.
- **Chemistry:** usable tool how-tos, no broad collection focused on chemistry that is widely adopted.
- **SRE:** several small, sound collections; none widely adopted.
- **Research synthesis:** no mature dedicated source.

## Bulk multi-profession importer (`scripts/import_external_skills.py`)

Added 2026-12-30 alongside expanding built-in profiles from 46 to **80** and built-in domain packs from 15 to **20** (adding Cloud/AWS/Azure/GCP/Cloudflare, Terraform/IaC, Kubernetes, Grafana/Observability, Cloud IAM/DFIR/Web3, Technical SEO, LLM/RAG, Mobile/Desktop/.NET/Embedded/Game/Payments, and Enterprise/Business/Regulated professions).

`scripts/import_external_skills.py` streams pinned tarballs **purely in memory** (never extracts executables or runs external scripts), rejects hidden/bidi Unicode, non-English bodies (>10 CJK chars), prompt-injection/bypass/destructive commands, shallow stubs (<400 chars), and files referencing missing sibling `scripts/` or `references/` assets, appends human-gate notes for regulated/live domains, and upserts clean standalone entries via `/mcp` `swarm_skill_upsert`:

| Repo | Pinned SHA | Licence (file checked) | Scope imported |
| --- | --- | --- | --- |
| [msitarzewski/agency-agents](https://github.com/msitarzewski/agency-agents) | `fd23acfd643df79c208da537d94a2ba7afc1fe6a` | MIT | 18 specialist divisions (`academic`, `design`, `engineering`, `finance`, `game-development`, `gis`, `healthcare`, `marketing`, `paid-media`, `product`, `project-management`, `research`, `sales`, `security`, `spatial-computing`, `specialized`, `support`, `testing`); excludes `strategy/`, `examples/`, `integrations/`, `scripts/`. |
| [wshobson/agents](https://github.com/wshobson/agents) | `6bd882757248cbe78282d8625b61fec169bf3045` | MIT | 22 gap plugins (`cloud-infrastructure`, `kubernetes-operations`, `observability-monitoring`, `seo-technical-optimization`, `seo-analysis-monitoring`, `cicd-automation`, `deployment-strategies`, `backend-api-security`, `llm-application-dev`, `llm-finetuning`, `machine-learning-ops`, `payment-processing`, `application-performance`, `performance-testing-review`, `dotnet-contribution`, `frontend-mobile-development`, `multi-platform-apps`, `arm-cortex-microcontrollers`, `blockchain-web3`, `hr-legal-compliance`, `customer-sales-automation`, `business-analytics`). |
| [MicrosoftDocs/Agent-Skills](https://github.com/MicrosoftDocs/Agent-Skills) | `245898aba94172cac5b2853283b207299ad8dd01` | CC-BY-4.0 | Official Azure service/architecture/Bicep/Pipelines `skills/*/SKILL.md` entries. |

Also noted for future manual review (not bulk-imported yet due to mixed scripts/plugin layouts): [alirezarezvani/claude-skills](https://github.com/alirezarezvani/claude-skills) (`40b19f35dbeb989f87fae219f700cbc7af635a61`, MIT).

Usage:

```sh
python scripts/import_external_skills.py --dry-run   # audit only
python scripts/import_external_skills.py             # upsert into running daemon
```
