# Stratio Simulation Comparison — Iteration 3

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter2_step3_clearance40.json`
- **Iter 3:** `sim_reports/iter3.json` (сырой лог: `sim_reports/iter3_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Base -> Iter3) | Top3/Slot% (Base -> Iter3) | Combat% (Base -> Iter3) | MedScore (Base -> Iter3) | Kills (Base -> Iter3) | Deaths (Base -> Iter3) | Lives (Iter3) | K/D (Base -> Iter3) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 7.1% -> 2.6% (-4.5%) | 2.37% -> 0.85% (-1.51%) | 76.9% -> 73.1% | 8067 -> 9345 (+1278) | 16 -> 36 | 19 -> 13 | 61 | 0.84 -> 2.77 |
| SwarmSiege | 3 | 46.4% -> 41.5% (-4.9%) | 15.47% -> 13.85% (-1.62%) | 79.9% -> 79.6% | 4055 -> 4787 (+732) | 85 -> 66 | 69 -> 51 | 99 | 1.23 -> 1.29 |
| TempoHybrid | 2 | 13.8% -> 14.3% (+0.5%) | 6.90% -> 7.13% (+0.23%) | 81.1% -> 82.3% | 3982 -> 3797 (-185) | 38 -> 19 | 37 -> 39 | 71 | 1.03 -> 0.49 |
| BorderBully | 2 | 8.7% -> 2.6% (-6.1%) | 4.34% -> 1.29% (-3.05%) | 79.0% -> 77.4% | 4627 -> 2732 (-1895) | 21 -> 10 | 33 -> 33 | 65 | 0.64 -> 0.30 |
| Opportunist | 2 | 15.7% -> 26.2% (+10.5%) | 7.83% -> 13.10% (+5.27%) | 80.7% -> 85.1% | 5753 -> 8441 (+2688) | 25 -> 36 | 32 -> 21 | 53 | 0.78 -> 1.71 |
| NodeSniper | 2 | 8.3% -> 8.7% (+0.4%) | 4.16% -> 4.37% (+0.21%) | 83.2% -> 81.1% | 4024 -> 3866 (-158) | 25 -> 18 | 39 -> 43 | 75 | 0.64 -> 0.42 |
| GreedyTurtle | 2 | 0.0% -> 4.1% (+4.1%) | 0.02% -> 2.06% (+2.04%) | 35.5% -> 32.4% | 606 -> 605 (-1) | 14 -> 14 | 7 -> 7 | 39 | 2.00 -> 2.00 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Baseline (iter2_step3) | Iter 3 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 143.50 s | 63.64 s | -79.86 s |
| pacing_lv2_med / p90 | 101s / 213s | 108s / 240s | +7s / +27s |
| pacing_lv3_med / p90 | 195s / 387s | 183s / 375s | -12s / -12s |
| pacing_hive_med | 128s | 134s | +6s |
| lv1_lifetime_med | 106s | 101s | -5s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.07 / 0.12 / 0.79 | 0.05 / 0.05 / 0.77 | -0.02 / -0.07 / -0.02 |
| PvP Unit kills/min (R1 / R2 / R3) | 51.0 / 263.5 / 1732.6 | 37.0 / 189.9 / 1238.8 | -13.9 / -73.6 / -493.9 |
| Avg drones alive (R1 / R2 / R3) | — | 28.6 / 73.3 / 426.6 | — |
| HQ Death Causes (Drones / TurretDrop / Combined) | 71.2% / 11.4% / 17.4% | 47.3% / 24.6% / 28.0% | -23.9% / +13.2% / +10.6% |
| turret_starvation_pct | 0.12% | 0.07% | -0.05% |
| avg_nodes_per_lv3_base | — | 1.11 | — |
| cross_ring_kills | 21 | 10 | -11 |
| pressure_field_drone_deaths | 105372 | 55576 | -49796 |
| pressure_deaths_by_src (garrison / combat / reinforce) | — | 2067 / 36469 / 17040 | — |
| pressure_deaths_by_profile (border_bully / other) | — | 3146 / 52430 | — |
| hive_intercept_kills | 11557 | 9846 | -1711 |
| bfs_cascade_loss_pct | 7.63% | 4.73% | -2.90% |
| repair_uses | 2484 | 2373 | -111 |
| repair_save_rate_pct | 3.2% | 5.1% | +1.9% |
| repair_energy_share_pct | 1.85% | 2.31% | +0.46% |
| tp_attack_count | 410 | 567 | +157 |
| tp_escape_count | 1018 | 1202 | +184 |
| escape_tp_success_pct | 58.0% | 65.9% | +7.9% |
| escape_tp_lv3_success_pct | 49.4% | 65.5% | +16.0% |

## 3. Kill Matrix (Iter 3, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 9 | 5 | 8 | 4 | 6 | 1 |
| SwarmSiege | 4 | 10 | 15 | 11 | 8 | 16 | 2 |
| TempoHybrid | 1 | 6 | 1 | 3 | 4 | 4 | 0 |
| BorderBully | 0 | 5 | 3 | 0 | 0 | 2 | 0 |
| Opportunist | 2 | 11 | 7 | 5 | 3 | 7 | 1 |
| NodeSniper | 0 | 7 | 3 | 3 | 0 | 3 | 2 |
| GreedyTurtle | 1 | 3 | 2 | 2 | 1 | 4 | 1 |
