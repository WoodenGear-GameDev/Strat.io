# Stratio Simulation Comparison — Iteration 12

Параметры прогона: `16 seeds × 15m`, `16 bots`, `seed-start 1000`.
- **Baseline:** `sim_reports/iter11.json`
- **Iter 12:** `sim_reports/iter12.json` (сырой лог: `sim_reports/iter12_report.txt`)

## 1. Archetype Matrix

| Profile | Slots | Top3% (Iter11 -> Iter12) | Top3/Slot% (Iter11 -> Iter12) | Combat% (I11 -> I12) | MedScore (I11 -> I12) | Kills (I11 -> I12) | Deaths (I11 -> I12) | Lives (I12) | K/D (I11 -> I12) | Avg Eng / Spd (I12) | Lv3 Eng / Spd (I12) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 8.2% -> 5.6% (-2.6%) | 2.75% -> 1.87% (-0.88%) | 70.5% -> 68.1% | 505 -> 460 (-45) | 66 -> 67 | 87 -> 104 | 152 | 0.76 -> 0.64 | 1.13 / 49.3 | 2.50 / 95.8 |
| SwarmSiege | 3 | 28.5% -> 29.7% (+1.2%) | 9.51% -> 9.91% (+0.40%) | 67.9% -> 70.3% | 989 -> 1089 (+100) | 151 -> 148 | 144 -> 137 | 185 | 1.05 -> 1.08 | 0.00 / 0.0 | 0.00 / 0.0 |
| TempoHybrid | 2 | 17.4% -> 15.2% (-2.2%) | 8.70% -> 7.60% (-1.10%) | 69.1% -> 71.0% | 655 -> 840 (+185) | 87 -> 90 | 83 -> 79 | 111 | 1.05 -> 1.14 | 0.84 / 25.5 | 1.68 / 44.8 |
| BorderBully | 2 | 5.9% -> 5.4% (-0.6%) | 2.97% -> 2.69% (-0.28%) | 64.3% -> 67.5% | 628 -> 504 (-124) | 53 -> 48 | 82 -> 80 | 112 | 0.65 -> 0.60 | 0.49 / 22.1 | 0.92 / 33.1 |
| Opportunist | 2 | 12.2% -> 11.7% (-0.5%) | 6.12% -> 5.87% (-0.25%) | 69.9% -> 68.7% | 742 -> 694 (-48) | 67 -> 58 | 87 -> 95 | 127 | 0.77 -> 0.61 | 0.55 / 24.7 | 0.91 / 28.6 |
| NodeSniper | 2 | 20.0% -> 24.4% (+4.5%) | 9.99% -> 12.22% (+2.23%) | 71.6% -> 73.6% | 1394 -> 1284 (-110) | 97 -> 119 | 73 -> 65 | 97 | 1.33 -> 1.83 | 0.00 / 0.0 | 0.00 / 0.0 |
| GreedyTurtle | 2 | 7.7% -> 7.9% (+0.2%) | 3.84% -> 3.96% (+0.12%) | 59.9% -> 58.6% | 935 -> 735 (-200) | 51 -> 50 | 32 -> 34 | 66 | 1.59 -> 1.47 | 0.00 / 0.0 | 0.00 / 0.0 |

## 2. Pacing, Ring Activity & Mechanical Diagnostics

| Metric | Iter 11 | Iter 12 | Delta |
| :--- | ---: | ---: | ---: |
| wall_sec | 52.30 s | 84.41 s | +32.11 s |
| pacing_lv2_med / p90 | 95s / 182s | 98s / 176s | +3s / -6s |
| pacing_lv3_med / p90 | 157s / 284s | 165s / 278s | +8s / -6s |
| pacing_hive_med | 92s | 100s | +8s |
| lv1_lifetime_med | 98s | 91s | -7s |
| PvP HQ kills/min (R1 / R2 / R3) | 0.15 / 0.35 / 1.95 | 0.18 / 0.29 / 2.00 | +0.03 / -0.06 / +0.05 |
| PvP Unit kills/min (R1 / R2 / R3) | 21.1 / 49.5 / 535.3 | 20.9 / 53.3 / 544.9 | -0.2 / +3.8 / +9.6 |
| Avg drones alive (R1 / R2 / R3) | 25.1 / 47.6 / 316.2 | 25.1 / 46.7 / 326.8 | +0.0 / -0.9 / +10.6 |
| HQ Death Causes (Drones / TurretDrop / Combined) | 67.5% / 13.4% / 19.0% | 62.1% / 15.7% / 22.2% | -5.4% / +2.3% / +3.2% |
| turret_starvation_pct | 0.11% | 0.10% | -0.01% |
| avg_nodes_per_lv3_base | 1.34 | 1.29 | -0.05 |
| cross_ring_kills | 53 | 45 | -8 |
| cross_ring_by_pair (r2->r1 / r3->r2 / r3->r1) | — | 12 / 21 / 12 | — |
| cross_ring_by_cause (drones / turret+combo) | — | 15 / 30 | — |
| pressure_field_drone_deaths | 4710 | 4688 | -22 |
| pressure_deaths_by_src (garrison / combat / reinforce) | 235 / 3606 / 869 | 175 / 3192 / 1321 | -60 / -414 / +452 |
| pressure_deaths_by_profile (border_bully / other) | 1057 / 3653 | 832 / 3856 | -225 / +203 |
| hive_intercept_kills | 4771 | 5159 | +388 |
| bfs_cascade_loss_pct | 7.92% | 7.50% | -0.42% |
| repair_uses | 4095 | 4069 | -26 |
| repair_save_rate_pct | 3.7% | 3.2% | -0.5% |
| repair_energy_share_pct | 4.12% | 3.92% | -0.20% |
| tp_attack_count | 593 | 935 | +342 |
| tp_escape_count | 2148 | 2381 | +233 |
| escape_tp_success_pct | 46.1% | 43.5% | -2.6% |
| escape_tp_lv3_success_pct | 33.6% | 32.2% | -1.4% |
| score_share_by_source (drones / modules / hq / pve) | 6.6% / 48.1% / 29.2% / 16.1% | 6.7% / 47.4% / 30.0% / 15.9% | +0.1% / -0.7% / +0.8% / -0.2% |
| factories_destroyed_per_min | 29.60 | 30.74 | +1.14 |
| engines_destroyed_per_min | 5.29 | 6.98 | +1.69 |
| los_redirected_shots_pct | 27.7% | 28.7% | +1.0% |

## 3. Kill Matrix (Iter 12, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 13 | 8 | 12 | 11 | 14 | 8 | 1 |
| SwarmSiege | 20 | 34 | 18 | 21 | 21 | 17 | 17 |
| TempoHybrid | 15 | 21 | 8 | 11 | 16 | 12 | 7 |
| BorderBully | 9 | 15 | 8 | 2 | 9 | 5 | 0 |
| Opportunist | 5 | 19 | 8 | 8 | 6 | 10 | 2 |
| NodeSniper | 22 | 32 | 15 | 17 | 21 | 7 | 5 |
| GreedyTurtle | 16 | 6 | 9 | 8 | 6 | 3 | 2 |
