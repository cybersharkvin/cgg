# Performance comparison

baseline : d66e380 feat(frameworks): Flask-AppBuilder/Flask-Admin routes, Spring DI roots, Ktor handlers (#17, #18, #26)
current  : d66e380 feat(frameworks): Flask-AppBuilder/Flask-Admin routes, Spring DI roots, Ktor handlers (#17, #18, #26) + uncommitted changes
samples  : median of 3 per repo
load     :  9:38  up 23 days, 19:56, 3 users, load averages: 9.65 6.79 5.03

| repo | 0.15.0 | 0.15.0 | delta |
|---|---|---|---|
| apex-recipes | 132 ms | 132 ms | +0.0% ⚠noise |
| app-4minitz-meteor | 184 ms | 164 ms | -10.9% |
| app-abpnextadmin-abp | 5418 ms | 5443 ms | +0.5% |
| app-actix-examples | 144 ms | 118 ms | -18.1% ⚠noise |
| app-adocasts-adonisjs | 196 ms | 202 ms | +3.1% |
| app-agentfleet-prism | 1503 ms | 1486 ms | -1.1% |
| app-agentic-devops-openai | 78 ms | 77 ms | -1.3% ⚠noise |
| app-ai-doc-gen-pydanticai | 32 ms | 30 ms | -6.2% ⚠noise |
| app-aiproxy-hangfire | 1372 ms | 1417 ms | +3.3% |
| app-akka-samples | 92 ms | 84 ms | -8.7% ⚠noise |
| app-alarik-vapor | 214 ms | 202 ms | -5.6% |
| app-alphapem-genie | 68 ms | 70 ms | +2.9% ⚠noise |
| app-amurex-robyn | 24 ms | 24 ms | +0.0% ⚠noise |
| app-annif-connexion | 106 ms | 115 ms | +8.5% ⚠noise |
| app-apisix-openresty | 443 ms | 452 ms | +2.0% |
| app-aptabase-fluentmigrator | 137 ms | 124 ms | -9.5% ⚠noise |
| app-arcos-plumber | 27 ms | 28 ms | +3.7% ⚠noise |
| app-arduinoagent-goa | 91 ms | 94 ms | +3.3% ⚠noise |
| app-askimo-langchain4j | 440 ms | 432 ms | -1.8% |
| app-asusctl-zbus | 125 ms | 130 ms | +4.0% ⚠noise |
| app-attic-flakeparts | 72 ms | 71 ms | -1.4% ⚠noise |
| app-austin-xxljob | 124 ms | 118 ms | -4.8% ⚠noise |
| app-automuteus-discordgo | 117 ms | 118 ms | +0.9% ⚠noise |
| app-avalonia-samples | 248 ms | 250 ms | +0.8% |
| app-awslambda-go | 73 ms | 68 ms | -6.8% ⚠noise |
| app-axum-cratesio | 539 ms | 534 ms | -0.9% |
| app-azure-functions-dotnet | 26 ms | 26 ms | +0.0% ⚠noise |
| app-azure-functions-js | 16 ms | 15 ms | -6.2% ⚠noise |
| app-azurecostcli-spectre | 68 ms | 67 ms | -1.5% ⚠noise |
| app-bamboobsc-struts | 2157 ms | 2145 ms | -0.6% |
| app-bambufarm-vaadin | 48 ms | 49 ms | +2.1% ⚠noise |
| app-barong-grape | 112 ms | 111 ms | -0.9% ⚠noise |
| app-basedosdados-prefect | 1391 ms | 1419 ms | +2.0% |
| app-betting-expressgateway | 75 ms | 75 ms | +0.0% ⚠noise |
| app-bewcloud-deno | 196 ms | 202 ms | +3.1% |
| app-black-click | 452 ms | 446 ms | -1.3% |
| app-blazor-samples | 745 ms | 736 ms | -1.2% |
| app-blazorgpt-semantickernel | 224 ms | 207 ms | -7.6% |
| app-bookworm-agentframework | 688 ms | 753 ms | +9.4% |
| app-brightsky-huey | 806 ms | 799 ms | -0.9% |
| app-bugbug-gcpfunctions | 450 ms | 463 ms | +2.9% |
| app-cachyos-makepkg | 120 ms | 120 ms | +0.0% ⚠noise |
| app-calcom-nextjs | 3174 ms | 3158 ms | -0.5% |
| app-caninclude-polka | 28 ms | 28 ms | +0.0% ⚠noise |
| app-canine-mcpruby | 366 ms | 391 ms | +6.8% |
| app-capturetheflag-luanti | 162 ms | 163 ms | +0.6% |
| app-cardmgmt-giraffe | 24 ms | 24 ms | +0.0% ⚠noise |
| app-carvera-firmware-cpp | 245 ms | 246 ms | +0.4% |
| app-casa-pundit | 380 ms | 374 ms | -1.6% |
| app-casdoor-beego | 1214 ms | 1192 ms | -1.8% |
| app-cassandre-dgs | 156 ms | 155 ms | -0.6% |
| app-cdk-examples | 429 ms | 438 ms | +2.1% |
| app-certd-midway | 1003 ms | 1028 ms | +2.5% |
| app-chaskiq-graphql | 311 ms | 339 ms | +9.0% |
| app-chocolateypackages-au | 308 ms | 310 ms | +0.6% |
| app-circuitbreaker-kong | 18 ms | 18 ms | +0.0% ⚠noise |
| app-ck-rmcp | 97 ms | 93 ms | -4.1% ⚠noise |
| app-clashverge-tauri | 268 ms | 264 ms | -1.5% |
| app-cljdoc-pedestal | 112 ms | 110 ms | -1.8% ⚠noise |
| app-cloudflare-workers | 130 ms | 129 ms | -0.8% ⚠noise |
| app-codeedit-combine | 196 ms | 195 ms | -0.5% |
| app-codegraph-rig | 214 ms | 225 ms | +5.1% |
| app-codeigniter-starter | 28 ms | 30 ms | +7.1% ⚠noise |
| app-codepilot-claudeagent | 724 ms | 726 ms | +0.3% |
| app-compounding-eng-dspy | 61 ms | 59 ms | -3.3% ⚠noise |
| app-concordium-gotham | 404 ms | 434 ms | +7.4% |
| app-container-argparser | 326 ms | 315 ms | -3.4% |
| app-context7-mcp | 166 ms | 164 ms | -1.2% |
| app-convertx-elysia | 56 ms | 56 ms | +0.0% ⚠noise |
| app-coolify-livewire | 5838 ms | 5897 ms | +1.0% |
| app-cospend-nextcloud | 136 ms | 146 ms | +7.4% ⚠noise |
| app-coworkers-cfagents | 155 ms | 160 ms | +3.2% |
| app-cozestudio-eino | 6349 ms | 6348 ms | -0.0% |
| app-crazyflie-cmsis | 605 ms | 612 ms | +1.2% |
| app-create-neoforge | 1748 ms | 1790 ms | +2.4% |
| app-crewai-studio-crewai | 34 ms | 34 ms | +0.0% ⚠noise |
| app-crnn-flux | 31 ms | 30 ms | -3.2% ⚠noise |
| app-cromwell-typegraphql | 351 ms | 360 ms | +2.6% |
| app-crossplane-controllerruntime | 273 ms | 281 ms | +2.9% |
| app-cuda-samples | 464 ms | 478 ms | +3.0% |
| app-dailynotes-quart | 50 ms | 50 ms | +0.0% ⚠noise |
| app-darkness-flame | 46 ms | 47 ms | +2.2% ⚠noise |
| app-dartpad-shelf | 390 ms | 384 ms | -1.5% |
| app-dascommitments-nservicebus | 989 ms | 1005 ms | +1.6% |
| app-dash-sample-apps | 344 ms | 334 ms | -2.9% |
| app-dataagent-mastra | 494 ms | 490 ms | -0.8% |
| app-dataverse-jsf | 989 ms | 993 ms | +0.4% |
| app-dataview-obsidian | 68 ms | 61 ms | -10.3% ⚠noise |
| app-deepwiki-rig | 85 ms | 86 ms | +1.2% ⚠noise |
| app-deerflow-langchain | 3093 ms | 3066 ms | -0.9% |
| app-deno-std | 534 ms | 552 ms | +3.4% |
| app-dexed-juce | 49 ms | 49 ms | +0.0% ⚠noise |
| app-diaspora-sidekiq | 425 ms | 402 ms | -5.4% |
| app-dickgrowerbot-teloxide | 156 ms | 160 ms | +2.6% |
| app-django-netbox | 1868 ms | 1840 ms | -1.5% |
| app-dokku-bats | 366 ms | 383 ms | +4.6% |
| app-domainwatchdog-symfony | 94 ms | 95 ms | +1.1% ⚠noise |
| app-druid-jaxrs | 4977 ms | 5079 ms | +2.0% |
| app-dvbfpga-vunit | 184 ms | 181 ms | -1.6% |
| app-eddi-quarkus | 3729 ms | 3781 ms | +1.4% |
| app-edrys-oak | 31 ms | 32 ms | +3.2% ⚠noise |
| app-elasticsuite-magento | 452 ms | 437 ms | -3.3% |
| app-equibles-mcp | 3566 ms | 3645 ms | +2.2% |
| app-eshop-aspnet | 204 ms | 202 ms | -1.0% |
| app-ethertum-bevy | 51 ms | 52 ms | +2.0% ⚠noise |
| app-eurorack-pmod-cocotb | 45 ms | 45 ms | +0.0% ⚠noise |
| app-facto-specs2 | 173 ms | 171 ms | -1.2% |
| app-fantomastools-lambda | 102 ms | 103 ms | +1.0% ⚠noise |
| app-fastapi-dispatch | 363 ms | 367 ms | +1.1% |
| app-ferrite-eframe | 430 ms | 414 ms | -3.7% |
| app-ferry-machinery | 2250 ms | 2205 ms | -2.0% |
| app-fiber-recipes | 180 ms | 180 ms | +0.0% |
| app-files-roslyn | 505 ms | 522 ms | +3.4% |
| app-firebase-samples | 138 ms | 146 ms | +5.8% ⚠noise |
| app-flameshot-qt | 997 ms | 1004 ms | +0.7% |
| app-flaskbb-flask | 235 ms | 244 ms | +3.8% |
| app-flinkplatform-flink | 593 ms | 559 ms | -5.7% |
| app-fpm-fortran | 123 ms | 123 ms | +0.0% ⚠noise |
| app-frankencoin-chainlink | 135 ms | 136 ms | +0.7% ⚠noise |
| app-fsautocomplete-expecto | 221 ms | 231 ms | +4.5% |
| app-fssnip-suave | 52 ms | 53 ms | +1.9% ⚠noise |
| app-fujinet-cmake | 2930 ms | 2887 ms | -1.5% |
| app-fvm-args | 110 ms | 111 ms | +0.9% ⚠noise |
| app-gcp-functions | 39 ms | 36 ms | -7.7% ⚠noise |
| app-geany-glib | 534 ms | 527 ms | -1.3% |
| app-ghcli-cobra | 627 ms | 599 ms | -4.5% |
| app-ghdash-bubbletea | 98 ms | 92 ms | -6.1% ⚠noise |
| app-ghost-express | 3488 ms | 3445 ms | -1.2% |
| app-ghostfolio-nestjs | 427 ms | 414 ms | -3.0% |
| app-ghostty-zig | 2325 ms | 2346 ms | +0.9% |
| app-gin-photoprism | 1814 ms | 1859 ms | +2.5% |
| app-gitbucket-slick | 1136 ms | 1118 ms | -1.6% |
| app-githubmcp-gosdk | 361 ms | 356 ms | -1.4% |
| app-gmail-automation-crewai | 20 ms | 20 ms | +0.0% ⚠noise |
| app-gobblin-temporal | 1387 ms | 1381 ms | -0.4% |
| app-gochoria-nats | 4274 ms | 4335 ms | +1.4% |
| app-godot-demos | 368 ms | 364 ms | -1.1% |
| app-golangflow-buffalo | 521 ms | 524 ms | +0.6% |
| app-gpt-researcher-langgraph | 234 ms | 227 ms | -3.0% |
| app-grace-orleans | 878 ms | 901 ms | +2.6% |
| app-grape-swagger | 58 ms | 56 ms | -3.4% ⚠noise |
| app-grocy-slim | 154 ms | 151 ms | -1.9% |
| app-gs-batch-processing | 19 ms | 19 ms | +0.0% ⚠noise |
| app-hackage-hedgehog | 181 ms | 190 ms | +5.0% |
| app-hadolint-hspec | 61 ms | 61 ms | +0.0% ⚠noise |
| app-harlequin-textual | 170 ms | 172 ms | +1.2% |
| app-heroku-oclif | 370 ms | 367 ms | -0.8% |
| app-hertz-examples | 310 ms | 313 ms | +1.0% |
| app-hertzbeat-springai | 3257 ms | 3179 ms | -2.4% |
| app-hexpm-ecto | 434 ms | 429 ms | -1.2% |
| app-hexstrike-mcp | 148 ms | 149 ms | +0.7% ⚠noise |
| app-homeassistant-lit | 1424 ms | 1420 ms | -0.3% |
| app-homebox-chi | 416 ms | 406 ms | -2.4% |
| app-hono-examples | 56 ms | 56 ms | +0.0% ⚠noise |
| app-hoverboard-stm32hal | 395 ms | 393 ms | -0.5% |
| app-hr-breaker-pydanticai | 60 ms | 63 ms | +5.0% ⚠noise |
| app-html2rss-roda | 98 ms | 96 ms | -2.0% ⚠noise |
| app-humhub-yii | 1427 ms | 1425 ms | -0.1% |
| app-hypothesis-pyramid | 1169 ms | 1192 ms | +2.0% |
| app-icecubes-widgetkit | 176 ms | 164 ms | -6.8% |
| app-immich-nestjs | 1079 ms | 1053 ms | -2.4% |
| app-importexcel-pester | 73 ms | 77 ms | +5.5% ⚠noise |
| app-inboxzero-vercelai | 1672 ms | 1655 ms | -1.0% |
| app-inovelli-hubitat | 104 ms | 107 ms | +2.9% ⚠noise |
| app-insights-feathers | 66 ms | 67 ms | +1.5% ⚠noise |
| app-instancescheduler-lambda | 127 ms | 130 ms | +2.4% ⚠noise |
| app-iotsharp-cap | 1583 ms | 1596 ms | +0.8% |
| app-itunesweb-padrino | 71 ms | 66 ms | -7.0% ⚠noise |
| app-jabref-javafx | 1382 ms | 1377 ms | -0.4% |
| app-jobapplication-crewai | 17 ms | 17 ms | +0.0% ⚠noise |
| app-jobserver-spark | 148 ms | 150 ms | +1.4% ⚠noise |
| app-julialang-franklin | 1755 ms | 1763 ms | +0.5% |
| app-jupyterhub-tornado | 153 ms | 148 ms | -3.3% |
| app-k8sgpt-mcpgo | 96 ms | 97 ms | +1.0% ⚠noise |
| app-kamal-thor | 98 ms | 96 ms | -2.0% ⚠noise |
| app-kapua-camel | 1547 ms | 1616 ms | +4.5% |
| app-kaset-foundationmodels | 445 ms | 462 ms | +3.8% |
| app-katrain-kivy | 74 ms | 79 ms | +6.8% ⚠noise |
| app-keepassxc-qttest | 3466 ms | 3502 ms | +1.0% |
| app-kestra-langchain4j | 2139 ms | 2143 ms | +0.2% |
| app-keycloak-config-cli | 217 ms | 218 ms | +0.5% |
| app-klibsio-springai | 321 ms | 299 ms | -6.9% |
| app-kong-oidc-kong | 18 ms | 18 ms | +0.0% ⚠noise |
| app-koreader-busted | 464 ms | 464 ms | +0.0% |
| app-kori-ktorclient | 1704 ms | 1734 ms | +1.8% |
| app-kotlinconf-ktor | 143 ms | 142 ms | -0.7% ⚠noise |
| app-kresus-typeorm | 149 ms | 149 ms | +0.0% ⚠noise |
| app-ksql-kafkastreams | 7159 ms | 7374 ms | +3.0% |
| app-kubepi-iris | 253 ms | 253 ms | +0.0% |
| app-kubesphere-gorestful | 553 ms | 552 ms | -0.2% |
| app-kythe-bazel | 664 ms | 628 ms | -5.4% |
| app-lanzaboote-nixostest | 47 ms | 46 ms | -2.1% ⚠noise |
| app-leancopilot-lean | 166 ms | 165 ms | -0.6% |
| app-lemmy-actix | 414 ms | 388 ms | -6.3% |
| app-libchecker-gradle | 486 ms | 539 ms | +10.9% |
| app-libxev-zig | 43 ms | 43 ms | +0.0% ⚠noise |
| app-lichess-riverpod | 3231 ms | 3209 ms | -0.7% |
| app-lipas-reitit | 376 ms | 378 ms | +0.5% |
| app-litestar-fullstack | 154 ms | 148 ms | -3.9% |
| app-lobsters-puma | 164 ms | 162 ms | -1.2% |
| app-loogle-lean | 25 ms | 24 ms | -4.0% ⚠noise |
| app-loom-agentcore | 253 ms | 244 ms | -3.6% |
| app-maiden-httpz | 65 ms | 67 ms | +3.1% ⚠noise |
| app-marktext-electron | 665 ms | 663 ms | -0.3% |
| app-marquez-dropwizard | 264 ms | 253 ms | -4.2% |
| app-masstransit-sample | 31 ms | 31 ms | +0.0% ⚠noise |
| app-mayfly-eino | 931 ms | 937 ms | +0.6% |
| app-mcmmo-bukkit | 278 ms | 259 ms | -6.8% |
| app-mediom-revel | 54 ms | 53 ms | -1.9% ⚠noise |
| app-memos-echo | 623 ms | 605 ms | -2.9% |
| app-meshtastic-arduino | 761 ms | 694 ms | -8.8% |
| app-metabase-compojure | 10163 ms | 10082 ms | -0.8% |
| app-metacpan-catalyst | 87 ms | 86 ms | -1.1% ⚠noise |
| app-micromdm-gokit | 117 ms | 117 ms | +0.0% ⚠noise |
| app-micronaut-graalapp | 19 ms | 18 ms | -5.3% ⚠noise |
| app-microwatt-vunit | 350 ms | 352 ms | +0.6% |
| app-mihon-android | 392 ms | 394 ms | +0.5% |
| app-mimic-kivy | 164 ms | 168 ms | +2.4% |
| app-mineadmin-swoole | 65 ms | 65 ms | +0.0% ⚠noise |
| app-mlserver-grpc | 186 ms | 185 ms | -0.5% |
| app-mobilerun-llamaindex | 130 ms | 135 ms | +3.8% ⚠noise |
| app-mobiletester-koog | 35 ms | 39 ms | +11.4% ⚠noise |
| app-mom6-esmf | 386 ms | 408 ms | +5.7% |
| app-monica-laravel | 1355 ms | 1379 ms | +1.8% |
| app-monogame-samples | 367 ms | 362 ms | -1.4% |
| app-moon-kratos | 1797 ms | 1818 ms | +1.2% |
| app-morphic-vercelai | 217 ms | 208 ms | -4.1% |
| app-mtgnode-sails | 35 ms | 34 ms | -2.9% ⚠noise |
| app-multiplayer-harmony | 172 ms | 174 ms | +1.2% |
| app-nanocl-ntex | 90 ms | 82 ms | -8.9% ⚠noise |
| app-nanoclaw-claude | 24 ms | 24 ms | +0.0% ⚠noise |
| app-navigation2-ros2 | 544 ms | 516 ms | -5.1% |
| app-neo-akkanet | 270 ms | 271 ms | +0.4% |
| app-neorv32-vhdl | 99 ms | 91 ms | -8.1% ⚠noise |
| app-netcorekevin-meai | 401 ms | 372 ms | -7.2% |
| app-networkingdsc-dsc | 75 ms | 75 ms | +0.0% ⚠noise |
| app-newscrawl-storm | 26 ms | 26 ms | +0.0% ⚠noise |
| app-nextcloud-android | 697 ms | 715 ms | +2.6% |
| app-nexusforever-rebus | 1133 ms | 1136 ms | +0.3% |
| app-npsp-apex | 2380 ms | 2268 ms | -4.7% |
| app-nsq-httprouter | 89 ms | 88 ms | -1.1% ⚠noise |
| app-nullclaw-websocket | 385 ms | 363 ms | -5.7% |
| app-nussknacker-flink | 2351 ms | 2317 ms | -1.4% |
| app-oca-project-odoo | 211 ms | 208 ms | -1.4% |
| app-ocamlci-alcotest | 120 ms | 123 ms | +2.5% ⚠noise |
| app-ocamlorg-dream | 557 ms | 561 ms | +0.7% |
| app-oil-neovim | 41 ms | 38 ms | -7.3% ⚠noise |
| app-oldata-dagster | 634 ms | 637 ms | +0.5% |
| app-ombi-quartz | 656 ms | 718 ms | +9.5% |
| app-oncall-falcon | 110 ms | 114 ms | +3.6% ⚠noise |
| app-opam-cmdliner | 204 ms | 201 ms | -1.5% |
| app-openboxes-grails | 1177 ms | 1178 ms | +0.1% |
| app-openclaw-semantickernel | 936 ms | 906 ms | -3.2% |
| app-opengamepadui-gdext | 403 ms | 426 ms | +5.7% |
| app-openkh-mcmaster | 899 ms | 880 ms | -2.1% |
| app-openmeter-watermill | 3957 ms | 3896 ms | -1.5% |
| app-openqa-minion | 455 ms | 431 ms | -5.3% |
| app-openreels-mastra | 82 ms | 80 ms | -2.4% ⚠noise |
| app-opensocial-drupal | 1024 ms | 1004 ms | -2.0% |
| app-ora-swifttesting | 105 ms | 98 ms | -6.7% ⚠noise |
| app-orbfirmware-zephyr | 103 ms | 102 ms | -1.0% ⚠noise |
| app-orchard-reqnroll | 2153 ms | 2133 ms | -0.9% |
| app-orleans-samples | 1516 ms | 1526 ms | +0.7% |
| app-outline-sequelize | 934 ms | 953 ms | +2.0% |
| app-owllook-sanic | 47 ms | 49 ms | +4.3% ⚠noise |
| app-pa11y-hapi | 95 ms | 94 ms | -1.1% ⚠noise |
| app-papercups-phoenix | 336 ms | 329 ms | -2.1% |
| app-partdb-apiplatform | 593 ms | 581 ms | -2.0% |
| app-passbolt-cakephp | 1424 ms | 1400 ms | -1.7% |
| app-pdalac-abaqus | 48 ms | 51 ms | +6.2% ⚠noise |
| app-pdns-boosttest | 1270 ms | 1219 ms | -4.0% |
| app-pelican-filament | 925 ms | 896 ms | -3.1% |
| app-perlmaven-dancer2 | 130 ms | 129 ms | -0.8% ⚠noise |
| app-pgmigrate-behave | 27 ms | 28 ms | +3.7% ⚠noise |
| app-piliplus-getx | 1677 ms | 1729 ms | +3.1% |
| app-pixlserv-martini | 18 ms | 17 ms | -5.6% ⚠noise |
| app-plausible-phoenix | 584 ms | 593 ms | +1.5% |
| app-pluto-httpjl | 128 ms | 127 ms | -0.8% ⚠noise |
| app-powertools-lambda | 1191 ms | 1195 ms | +0.3% |
| app-predimarkt-ihp | 42 ms | 49 ms | +16.7% ⚠noise |
| app-proxmoxve-homeassistant | 74 ms | 73 ms | -1.4% ⚠noise |
| app-pydantic-core | 208 ms | 210 ms | +1.0% |
| app-pydis-bot-discord | 139 ms | 139 ms | +0.0% ⚠noise |
| app-pyenv-bats | 217 ms | 218 ms | +0.5% |
| app-pygpt-llamaindex | 1913 ms | 1872 ms | -2.1% |
| app-pywallet-kivy | 36 ms | 36 ms | +0.0% ⚠noise |
| app-qbit-rig | 365 ms | 365 ms | +0.0% |
| app-quack-oak | 193 ms | 182 ms | -5.7% |
| app-qubesfirewall-mirage | 22 ms | 22 ms | +0.0% ⚠noise |
| app-quotesbot-scrapy | 13 ms | 13 ms | +0.0% ⚠noise |
| app-qutebrowser-qt | 430 ms | 440 ms | +2.3% |
| app-rails-mastodon | 1574 ms | 1548 ms | -1.7% |
| app-ravada-mojolicious | 301 ms | 299 ms | -0.7% |
| app-realworld-scotty | 25 ms | 26 ms | +4.0% ⚠noise |
| app-realworld-tide | 39 ms | 37 ms | -5.1% ⚠noise |
| app-reaparr-fastendpoints | 1283 ms | 1327 ms | +3.4% |
| app-rebar3-eunit | 135 ms | 141 ms | +4.4% ⚠noise |
| app-redisbloom-redismodule | 76 ms | 75 ms | -1.3% ⚠noise |
| app-refly-langchain | 640 ms | 643 ms | +0.5% |
| app-reggie-restify | 16 ms | 15 ms | -6.2% ⚠noise |
| app-relaticle-laravelmcp | 1720 ms | 1758 ms | +2.2% |
| app-repath-reframe | 154 ms | 149 ms | -3.2% |
| app-resque-sinatra | 63 ms | 67 ms | +6.3% ⚠noise |
| app-retraced-tsoa | 136 ms | 135 ms | -0.7% ⚠noise |
| app-revel-backend-ninja | 1353 ms | 1327 ms | -1.9% |
| app-riemann-httpkit | 77 ms | 77 ms | +0.0% ⚠noise |
| app-rn-expensify | 7839 ms | 7699 ms | -1.8% |
| app-robbb-serenity | 49 ms | 49 ms | +0.0% ⚠noise |
| app-rocketchat-reactnative | 807 ms | 870 ms | +7.8% |
| app-rskey-kani | 1522 ms | 1505 ms | -1.1% |
| app-rubyevents-rubyllm | 3831 ms | 3743 ms | -2.3% |
| app-rubygems-rails | 425 ms | 425 ms | +0.0% |
| app-ruoyiai-langchain4j | 612 ms | 603 ms | -1.5% |
| app-ruoyivuepro-flowable | 4246 ms | 4240 ms | -0.1% |
| app-saleor-celery | 1777 ms | 1798 ms | +1.2% |
| app-salvo-examples | 1429 ms | 1373 ms | -3.9% |
| app-saplib-jenkins | 619 ms | 622 ms | +0.5% |
| app-scastie-scalajs | 123 ms | 120 ms | -2.4% ⚠noise |
| app-scavenger-grpc | 208 ms | 201 ms | -3.4% |
| app-scriptsirssi-irssi | 268 ms | 279 ms | +4.1% |
| app-sdwebui-gradio | 147 ms | 153 ms | +4.1% ⚠noise |
| app-sequelace-appkit | 456 ms | 455 ms | -0.2% |
| app-sequin-oban | 317 ms | 306 ms | -3.5% |
| app-serverless-examples | 230 ms | 232 ms | +0.9% |
| app-shatteredpd-libgdx | 529 ms | 527 ms | -0.4% |
| app-shellcheck-quickcheck | 139 ms | 140 ms | +0.7% ⚠noise |
| app-shlink-roadrunner | 169 ms | 168 ms | -0.6% |
| app-shoot-typeorm | 86 ms | 85 ms | -1.2% ⚠noise |
| app-shopping-loopback | 50 ms | 51 ms | +2.0% ⚠noise |
| app-shuttle-examples | 103 ms | 102 ms | -1.0% ⚠noise |
| app-simplenote-coredata | 190 ms | 179 ms | -5.8% |
| app-skybridge-dartfrog | 116 ms | 115 ms | -0.9% ⚠noise |
| app-smoothie-kivy | 58 ms | 57 ms | -1.7% ⚠noise |
| app-smoothieware-cpp | 196 ms | 178 ms | -9.2% |
| app-snkrx-love2d | 99 ms | 100 ms | +1.0% ⚠noise |
| app-snlquest-kivy | 1295 ms | 1307 ms | +0.9% |
| app-socialhome-dramatiq | 112 ms | 112 ms | +0.0% ⚠noise |
| app-sodium-mixin | 219 ms | 208 ms | -5.0% |
| app-solidinvoice-mcpphp | 586 ms | 621 ms | +6.0% |
| app-spacebot-rig | 541 ms | 521 ms | -3.7% |
| app-spi-vapor | 200 ms | 200 ms | +0.0% |
| app-spring-mall | 247 ms | 256 ms | +3.6% |
| app-sqlitevec-sqlite | 118 ms | 111 ms | -5.9% ⚠noise |
| app-squeezelite-espidf | 1094 ms | 1125 ms | +2.8% |
| app-stackage-yesod | 73 ms | 73 ms | +0.0% ⚠noise |
| app-standardnotes-inversify | 2045 ms | 2049 ms | +0.2% |
| app-storm-dspy | 48 ms | 50 ms | +4.2% ⚠noise |
| app-storm-starter | 1612 ms | 1627 ms | +0.9% |
| app-streama-grails | 383 ms | 396 ms | +3.4% |
| app-superposition-leptos | 1254 ms | 1249 ms | -0.4% |
| app-swate-saturn | 692 ms | 753 ms | +8.8% |
| app-symfony-demo | 42 ms | 43 ms | +2.4% ⚠noise |
| app-symfony-messenger | 4662 ms | 4385 ms | -5.9% |
| app-temporal-samples | 147 ms | 148 ms | +0.7% ⚠noise |
| app-tenk-openai | 16 ms | 17 ms | +6.2% ⚠noise |
| app-terminus-hanami | 247 ms | 253 ms | +2.4% |
| app-terraformmcp-mcpgo | 146 ms | 146 ms | +0.0% ⚠noise |
| app-tfserving-grpc | 205 ms | 203 ms | -1.0% |
| app-thingsboard-concurrent | 4953 ms | 4939 ms | -0.3% |
| app-thunder-equatable | 679 ms | 697 ms | +2.7% |
| app-tigerbeetle-zig | 442 ms | 434 ms | -1.8% |
| app-tjbot-jda | 112 ms | 111 ms | -0.9% ⚠noise |
| app-toiletmap-yoga | 316 ms | 314 ms | -0.6% |
| app-torch-ultralytics | 283 ms | 271 ms | -4.2% |
| app-tracecat-temporal | 2730 ms | 2728 ms | -0.1% |
| app-trailblaze-koog | 2173 ms | 2256 ms | +3.8% |
| app-translationplugin-intellij | 140 ms | 141 ms | +0.7% ⚠noise |
| app-tweetconf-shiny | 19 ms | 18 ms | -5.3% ⚠noise |
| app-ucupaint-blender | 203 ms | 190 ms | -6.4% |
| app-unity-boat | 165 ms | 172 ms | +4.2% |
| app-unity-gamekit | 164 ms | 164 ms | +0.0% |
| app-utaformatix-kotlinjs | 73 ms | 73 ms | +0.0% ⚠noise |
| app-vaultwarden-rocket | 244 ms | 251 ms | +2.9% |
| app-vernemq-cowboy | 166 ms | 158 ms | -4.8% |
| app-vernissage-vaporqueues | 326 ms | 344 ms | +5.5% |
| app-vscodeprgithub-vscode | 296 ms | 292 ms | -1.4% |
| app-waifuvault-tsed | 141 ms | 142 ms | +0.7% ⚠noise |
| app-wastewater-targets | 52 ms | 52 ms | +0.0% ⚠noise |
| app-watchlistarr-http4s | 30 ms | 30 ms | +0.0% ⚠noise |
| app-waybar-catch2 | 143 ms | 141 ms | -1.4% ⚠noise |
| app-wazuh-autopilot-strands | 78 ms | 81 ms | +3.8% ⚠noise |
| app-webjars-zio | 65 ms | 63 ms | -3.1% ⚠noise |
| app-wificonnect-iron | 28 ms | 27 ms | -3.6% ⚠noise |
| app-wingman-langchain | 79 ms | 88 ms | +11.4% ⚠noise |
| app-wiredoor-routingcontrollers | 81 ms | 80 ms | -1.2% ⚠noise |
| app-wiregui-nicegui | 63 ms | 63 ms | +0.0% ⚠noise |
| app-wishlist-remix | 18 ms | 18 ms | +0.0% ⚠noise |
| app-wordpecker-openaiagents | 59 ms | 59 ms | +0.0% ⚠noise |
| app-wordpress | 1538 ms | 1560 ms | +1.4% |
| app-wordpress-android | 2079 ms | 2044 ms | -1.7% |
| app-workadventure-phaser | 963 ms | 971 ms | +0.8% |
| app-workerstunnel-cloudflare | 25 ms | 25 ms | +0.0% ⚠noise |
| app-xfr-hyper | 142 ms | 140 ms | -1.4% ⚠noise |
| app-xrviz-panel | 31 ms | 31 ms | +0.0% ⚠noise |
| app-yapi-koa | 2188 ms | 2178 ms | -0.5% |
| app-yq-shunit2 | 124 ms | 125 ms | +0.8% ⚠noise |
| app-zen7-payment-a2a | 31 ms | 31 ms | +0.0% ⚠noise |
| app-zenplayer-kivy | 36 ms | 36 ms | +0.0% ⚠noise |
| app-zero-cfagents | 245 ms | 245 ms | +0.0% |
| app-zls-zig | 92 ms | 95 ms | +3.3% ⚠noise |
| app-zmk-zephyr | 355 ms | 358 ms | +0.8% |
| app-zpool-opium | 312 ms | 304 ms | -2.6% |
| app-zrythm-cpm | 7006 ms | 7032 ms | +0.4% |
| **TOTAL** | **277385 ms** | **277169 ms** | **-0.1%** |

⚠noise = baseline under 150ms; a few ms of jitter reads as several percent.

MEASUREMENT NOISE FLOOR IS ROUGHLY 1-1.5% ON THIS TOTAL. Two identical
runs of the same commits differ by that much. Do not report a total
delta under ~2% as an improvement or a regression — report it as flat.
To claim a real change, run this twice and check the spread first.

If the new version enables work by default that the baseline lacked,
say so in the CHANGELOG — the delta is not pure overhead.
