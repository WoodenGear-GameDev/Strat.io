# Stratio Simulation Comparison — Iteration 8

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter7.json`
- **Iter 8:** `sim_reports/iter8.json` (сырой лог: `sim_reports/iter8_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter7 -> Iter8) | Top3/Slot% (Iter7 -> Iter8) | Combat% (Iter7 -> Iter8) | MedScore (Iter7 -> Iter8) | Kills (Iter7 -> Iter8) | Deaths (Iter7 -> Iter8) | Lives (Iter7 -> Iter8) | K/D (Iter7 -> Iter8) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 5.7% -> 6.0% (+0.4%) | 1.89% -> 2.01% (+0.12%) | 66.7% -> 67.2% | 2575 -> 1903 (-672) | 47 -> 30 | 26 -> 28 | 74 -> 76 | 1.81 -> 1.07 |
| SwarmSiege | 3 | 40.4% -> 42.4% (+2.0%) | 13.46% -> 14.12% (+0.66%) | 80.6% -> 80.8% | 1866 -> 1181 (-685) | 62 -> 82 | 65 -> 62 | 113 -> 110 | 0.95 -> 1.32 |
| TempoHybrid | 2 | 12.2% -> 8.5% (-3.7%) | 6.08% -> 4.23% (-1.85%) | 80.7% -> 79.2% | 1472 -> 860 (-612) | 24 -> 28 | 33 -> 42 | 65 -> 74 | 0.73 -> 0.67 |
| BorderBully | 2 | 1.9% -> 2.0% (+0.1%) | 0.94% -> 1.00% (+0.06%) | 76.7% -> 76.0% | 1884 -> 618 (-1266) | 16 -> 12 | 30 -> 42 | 62 -> 74 | 0.53 -> 0.29 |
| Opportunist | 2 | 17.0% -> 21.3% (+4.3%) | 8.52% -> 10.65% (+2.13%) | 82.1% -> 81.5% | 1643 -> 1039 (-604) | 21 -> 36 | 35 -> 39 | 67 -> 71 | 0.60 -> 0.92 |
| NodeSniper | 2 | 17.0% -> 18.3% (+1.3%) | 8.52% -> 9.17% (+0.65%) | 83.1% -> 81.1% | 1966 -> 1144 (-822) | 26 -> 40 | 38 -> 35 | 70 -> 67 | 0.68 -> 1.14 |
| GreedyTurtle | 2 | 5.8% -> 1.5% (-4.3%) | 2.91% -> 0.77% (-2.15%) | 41.3% -> 41.8% | 1850 -> 605 (-1245) | 26 -> 18 | 4 -> 12 | 36 -> 44 | 6.50 -> 1.50 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 7 | Iter 8 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 43.94 s | 58.26 s | +14.32 s |
| pacing_lv2_med / p90 | 106s / 274s | 111s / 275s | +5s / +1s |
| pacing_lv3_med / p90 | 190s / 430s | 202s / 418s | +12s / -12s |
| pacing_hive_med | 116s | 121s | +5s |
| lv1_lifetime_med | 124s | 117s | -7s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.07 / 0.02 / 0.87 | 0.07 / 0.06 / 0.95 | +0.00 / +0.04 / +0.08 |
| PvP Unit kills/min (R1 / R2 / R3) | 29.2 / 58.4 / 1249.2 | 31.1 / 56.6 / 1123.7 | +1.9 / -1.8 / -125.5 |
| Avg drones alive (R1 / R2 / R3) | 22.9 / 39.8 / 367.5 | 24.0 / 39.4 / 393.5 | +1.1 / -0.4 / +26.0 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 45.9% / 33.8% / 20.3% | 54.6% / 19.6% / 25.8% | +8.7% / -14.2% / +5.5% |
| turret_starvation_pct | 0.11% | 2.38% | +2.27% |
| avg_nodes_per_lv3_base | 1.13 | 1.14 | +0.01 |
| cross_ring_kills | 2 | 5 | +3 |
| pressure_field_drone_deaths | 5558 | 6074 | +516 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2590 / 2747 / 221 | 2794 / 3055 / 225 | +204 / +308 / +4 |
| pressure_deaths_by_profile (border_bully / other) | 385 / 5173 | 542 / 5532 | +157 / +359 |
| hive_intercept_kills | 7166 | 8133 | +967 |
| bfs_cascade_loss_pct | 3.17% | 4.60% | +1.43% |
| repair_uses | 2693 | 2660 | -33 |
| repair_save_rate_pct | 5.7% | 5.8% | +0.1% |
| repair_energy_share_pct | 2.97% | 2.63% | -0.34% |
| tp_attack_count | 661 | 686 | +25 |
| tp_escape_count | 1230 | 1361 | +131 |
| escape_tp_success_pct | 77.2% | 72.9% | -4.3% |
| escape_tp_lv3_success_pct | 75.1% | 69.1% | -6.0% |
| score_share_by_source (drones / modules / hq / pve) | — | 15.2% / 61.7% / 12.2% / 10.9% | — |

## 3. Kill Matrix (Iter 8, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 6 | 3 | 8 | 6 | 3 | 1 | 3 |
| SwarmSiege | 8 | 21 | 9 | 12 | 15 | 14 | 3 |
| TempoHybrid | 3 | 6 | 2 | 5 | 4 | 6 | 2 |
| BorderBully | 0 | 5 | 2 | 0 | 2 | 1 | 2 |
| Opportunist | 1 | 10 | 7 | 6 | 6 | 5 | 1 |
| NodeSniper | 4 | 14 | 9 | 7 | 3 | 3 | 0 |
| GreedyTurtle | 3 | 2 | 3 | 1 | 5 | 3 | 1 |
