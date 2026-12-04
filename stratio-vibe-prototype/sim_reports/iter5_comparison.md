# Stratio Simulation Comparison — Iteration 5

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter4.json`
- **Iter 5:** `sim_reports/iter5.json` (сырой лог: `sim_reports/iter5_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter4 -> Iter5) | Top3/Slot% (Iter4 -> Iter5) | Combat% (Iter4 -> Iter5) | MedScore (Iter4 -> Iter5) | Kills (Iter4 -> Iter5) | Deaths (Iter4 -> Iter5) | Lives (Iter4 -> Iter5) | K/D (Iter4 -> Iter5) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 3.0% -> 4.4% (+1.4%) | 0.99% -> 1.46% (+0.47%) | 70.4% -> 69.6% | 2086 -> 2373 (+287) | 18 -> 23 | 13 -> 33 | 61 -> 81 | 1.38 -> 0.70 |
| SwarmSiege | 3 | 47.2% -> 58.7% (+11.5%) | 15.72% -> 19.56% (+3.84%) | 81.7% -> 81.5% | 1519 -> 2695 (+1176) | 85 -> 130 | 61 -> 48 | 109 -> 96 | 1.39 -> 2.71 |
| TempoHybrid | 2 | 13.1% -> 8.7% (-4.4%) | 6.56% -> 4.35% (-2.21%) | 81.8% -> 76.4% | 1597 -> 1299 (-298) | 31 -> 17 | 37 -> 49 | 69 -> 81 | 0.84 -> 0.35 |
| BorderBully | 2 | 2.2% -> 1.0% (-1.2%) | 1.08% -> 0.48% (-0.60%) | 79.7% -> 77.3% | 1216 -> 1293 (+77) | 18 -> 19 | 31 -> 35 | 63 -> 67 | 0.58 -> 0.54 |
| Opportunist | 2 | 19.3% -> 14.6% (-4.6%) | 9.63% -> 7.32% (-2.31%) | 82.9% -> 81.1% | 1402 -> 1279 (-123) | 36 -> 35 | 40 -> 41 | 72 -> 73 | 0.90 -> 0.85 |
| NodeSniper | 2 | 14.4% -> 11.1% (-3.4%) | 7.22% -> 5.53% (-1.68%) | 82.2% -> 78.7% | 1455 -> 1322 (-133) | 22 -> 16 | 42 -> 52 | 74 -> 84 | 0.52 -> 0.31 |
| GreedyTurtle | 2 | 0.9% -> 1.6% (+0.7%) | 0.45% -> 0.78% (+0.33%) | 37.5% -> 42.3% | 474 -> 764 (+290) | 10 -> 14 | 10 -> 15 | 42 -> 47 | 1.00 -> 0.93 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 4 | Iter 5 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 70.64 s | 62.62 s | -8.02 s |
| pacing_lv2_med / p90 | 109s / 238s | 112s / 269s | +3s / +31s |
| pacing_lv3_med / p90 | 180s / 398s | 206s / 418s | +26s / +20s |
| pacing_hive_med | 104s | 111s | +7s |
| lv1_lifetime_med | 117s | 99s | -18s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.08 / 0.06 / 0.84 | 0.11 / 0.01 / 1.02 | +0.03 / -0.05 / +0.18 |
| PvP Unit kills/min (R1 / R2 / R3) | 29.9 / 57.0 / 1330.2 | 30.7 / 62.6 / 1130.3 | +0.8 / +5.6 / -199.8 |
| Avg drones alive (R1 / R2 / R3) | 23.5 / 37.6 / 481.5 | 26.5 / 41.0 / 465.8 | +3.0 / +3.4 / -15.7 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 66.7% / 14.1% / 19.2% | 63.7% / 15.4% / 20.9% | -3.0% / +1.3% / +1.7% |
| turret_starvation_pct | 0.08% | 0.07% | -0.01% |
| avg_nodes_per_lv3_base | 1.14 | 1.11 | -0.03 |
| cross_ring_kills | 5 | 4 | -1 |
| pressure_field_drone_deaths | 5826 | 6872 | +1046 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 2817 / 2809 / 200 | 3150 / 3479 / 243 | +333 / +670 / +43 |
| pressure_deaths_by_profile (border_bully / other) | 424 / 5402 | 519 / 6353 | +95 / +951 |
| hive_intercept_kills | 7368 | 7313 | -55 |
| bfs_cascade_loss_pct | 4.47% | 4.86% | +0.39% |
| repair_uses | 2462 | 2481 | +19 |
| repair_save_rate_pct | 5.4% | 4.6% | -0.8% |
| repair_energy_share_pct | 2.29% | 2.89% | +0.60% |
| tp_attack_count | 365 | 424 | +59 |
| tp_escape_count | 823 | 697 | -126 |
| escape_tp_success_pct | 72.7% | 79.2% | +6.5% |
| escape_tp_lv3_success_pct | 68.8% | 77.3% | +8.5% |

## 3. Kill Matrix (Iter 5, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 3 | 5 | 3 | 2 | 5 | 2 |
| SwarmSiege | 18 | 17 | 24 | 16 | 19 | 27 | 9 |
| TempoHybrid | 1 | 4 | 2 | 1 | 4 | 5 | 0 |
| BorderBully | 4 | 3 | 5 | 1 | 2 | 3 | 1 |
| Opportunist | 0 | 10 | 10 | 4 | 6 | 5 | 0 |
| NodeSniper | 2 | 7 | 2 | 2 | 3 | 0 | 0 |
| GreedyTurtle | 3 | 1 | 0 | 5 | 2 | 2 | 1 |
