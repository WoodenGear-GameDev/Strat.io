# Stratio Simulation Comparison — Iteration 4

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter3.json`
- **Iter 4:** `sim_reports/iter4.json` (сырой лог: `sim_reports/iter4_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter3 -> Iter4) | Top3/Slot% (Iter3 -> Iter4) | Combat% (Iter3 -> Iter4) | MedScore (Iter3 -> Iter4) | Kills (Iter3 -> Iter4) | Deaths (Iter3 -> Iter4) | Lives (Iter3 -> Iter4) | K/D (Iter3 -> Iter4) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 2.6% -> 3.0% (+0.4%) | 0.85% -> 0.99% (+0.13%) | 73.1% -> 70.4% | 9345 -> 2086 (-7259) | 36 -> 18 | 13 -> 13 | 61 -> 61 | 2.77 -> 1.38 |
| SwarmSiege | 3 | 41.5% -> 47.2% (+5.6%) | 13.85% -> 15.72% (+1.87%) | 79.6% -> 81.7% | 4787 -> 1519 (-3268) | 66 -> 85 | 51 -> 61 | 99 -> 109 | 1.29 -> 1.39 |
| TempoHybrid | 2 | 14.3% -> 13.1% (-1.1%) | 7.13% -> 6.56% (-0.57%) | 82.3% -> 81.8% | 3797 -> 1597 (-2200) | 19 -> 31 | 39 -> 37 | 71 -> 69 | 0.49 -> 0.84 |
| BorderBully | 2 | 2.6% -> 2.2% (-0.4%) | 1.29% -> 1.08% (-0.21%) | 77.4% -> 79.7% | 2732 -> 1216 (-1516) | 10 -> 18 | 33 -> 31 | 65 -> 63 | 0.30 -> 0.58 |
| Opportunist | 2 | 26.2% -> 19.3% (-6.9%) | 13.10% -> 9.63% (-3.47%) | 85.1% -> 82.9% | 8441 -> 1402 (-7039) | 36 -> 36 | 21 -> 40 | 53 -> 72 | 1.71 -> 0.90 |
| NodeSniper | 2 | 8.7% -> 14.4% (+5.7%) | 4.37% -> 7.22% (+2.85%) | 81.1% -> 82.2% | 3866 -> 1455 (-2411) | 18 -> 22 | 43 -> 42 | 75 -> 74 | 0.42 -> 0.52 |
| GreedyTurtle | 2 | 4.1% -> 0.9% (-3.2%) | 2.06% -> 0.45% (-1.61%) | 32.4% -> 37.5% | 605 -> 474 (-131) | 14 -> 10 | 7 -> 10 | 39 -> 42 | 2.00 -> 1.00 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 3 | Iter 4 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 63.64 s | 70.64 s | +7.00 s |
| pacing_lv2_med / p90 | 108s / 240s | 109s / 238s | +1s / -2s |
| pacing_lv3_med / p90 | 183s / 375s | 180s / 398s | -3s / +23s |
| pacing_hive_med | 134s | 104s | -30s |
| lv1_lifetime_med | 101s | 117s | +16s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.05 / 0.05 / 0.77 | 0.08 / 0.06 / 0.84 | +0.03 / +0.01 / +0.07 |
| PvP Unit kills/min (R1 / R2 / R3) | 37.0 / 189.9 / 1238.8 | 29.9 / 57.0 / 1330.2 | -7.1 / -132.9 / +91.4 |
| Avg drones alive (R1 / R2 / R3) | 28.6 / 73.3 / 426.6 | 23.5 / 37.6 / 481.5 | -5.1 / -35.7 / +54.9 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 47.3% / 24.6% / 28.0% | 66.7% / 14.1% / 19.2% | +19.4% / -10.5% / -8.8% |
| turret_starvation_pct | 0.07% | 0.08% | +0.01% |
| avg_nodes_per_lv3_base | 1.11 | 1.14 | +0.03 |
| cross_ring_kills | 10 | 5 | -5 |
| pressure_field_drone_deaths | 55576 | 5826 | -49750 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2067 / 36469 / 17040 | 2817 / 2809 / 200 | +750 / -33660 / -16840 |
| pressure_deaths_by_profile (border_bully / other) | 3146 / 52430 | 424 / 5402 | -2722 / -47028 |
| hive_intercept_kills | 9846 | 7368 | -2478 |
| bfs_cascade_loss_pct | 4.73% | 4.47% | -0.26% |
| repair_uses | 2373 | 2462 | +89 |
| repair_save_rate_pct | 5.1% | 5.4% | +0.3% |
| repair_energy_share_pct | 2.31% | 2.29% | -0.02% |
| tp_attack_count | 567 | 365 | -202 |
| tp_escape_count | 1202 | 823 | -379 |
| escape_tp_success_pct | 65.9% | 72.7% | +6.8% |
| escape_tp_lv3_success_pct | 65.5% | 68.8% | +3.3% |

## 3. Kill Matrix (Iter 4, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 0 | 4 | 7 | 5 | 2 | 0 | 0 |
| SwarmSiege | 3 | 20 | 8 | 12 | 17 | 19 | 6 |
| TempoHybrid | 1 | 7 | 6 | 5 | 7 | 5 | 0 |
| BorderBully | 1 | 11 | 2 | 0 | 2 | 2 | 0 |
| Opportunist | 0 | 13 | 7 | 3 | 4 | 7 | 2 |
| NodeSniper | 3 | 4 | 7 | 2 | 2 | 3 | 1 |
| GreedyTurtle | 2 | 2 | 0 | 1 | 3 | 2 | 0 |
