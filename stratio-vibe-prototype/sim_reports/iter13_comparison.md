# Stratio Simulation Comparison — Iteration 13

Параметры прогонов:
- **Iter 13 (основной срез, `16 seeds × 20m`, `16 bots`, `seed-start 1000`):** `sim_reports/iter13_20m.json` (сырой лог: `sim_reports/iter13_20m_report.txt`)
- **Iter 13 (сравнение темпа, `16 seeds × 15m`, `16 bots`, `seed-start 1000`):** `sim_reports/iter13_15m.json` (сырой лог: `sim_reports/iter13_15m_report.txt`)
- **Baseline (`16 seeds × 15m`):** `sim_reports/iter12.json`

## 1. Archetype Matrix (Iter 13 — `16 seeds × 20m` vs `15m` A/B против Iter 12)

| Profile | Slots | Top3/Slot% (I12 15m -> I13 15m \| I13 20m) | Combat% (I13 20m) | MedScore (I12 -> I13 15m \| 20m) | Kills / Deaths (I13 20m) | K/D (I12 -> I13 15m \| 20m) | Lv3 Eng / Spd (I13 15m \| 20m) |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 3 | 1.87% -> 6.87% \| 6.09% | 72.3% | 460 -> 545 \| 697 | 137 / 81 | 0.64 -> 1.70 \| 1.69 | 1.68 / 113.7 \| 1.64 / 104.3 |
| SwarmSiege | 3 | 9.91% -> 5.97% \| 6.50% | 73.3% | 1089 -> 359 \| 400 | 114 / 200 | 1.08 -> 0.57 \| 0.57 | 0.00 / 0.0 \| 0.00 / 0.0 |
| TempoHybrid | 2 | 7.60% -> 7.01% \| 6.04% | 76.4% | 840 -> 584 \| 852 | 101 / 86 | 1.14 -> 1.00 \| 1.17 | 1.49 / 78.5 \| 1.46 / 79.1 |
| BorderBully | 2 | 2.69% -> 6.53% \| 4.93% | 77.4% | 504 -> 912 \| 757 | 88 / 73 | 0.60 -> 1.67 \| 1.21 | 0.77 / 51.5 \| 0.81 / 57.6 |
| Opportunist | 2 | 5.87% -> 4.86% \| 3.29% | 77.4% | 694 -> 452 \| 490 | 51 / 104 | 0.61 -> 0.63 \| 0.49 | 0.80 / 51.8 \| 0.82 / 48.7 |
| NodeSniper | 2 | 12.22% -> 3.78% \| 5.19% | 78.3% | 1284 -> 428 \| 295 | 67 / 107 | 1.83 -> 0.58 \| 0.63 | 0.00 / 0.0 \| 0.00 / 0.0 |
| GreedyTurtle | 2 | 3.96% -> 8.56% \| 11.66% | 58.9% | 735 -> 865 \| 2086 | 88 / 20 | 1.47 -> 2.95 \| 4.40 | 0.00 / 0.0 \| 0.00 / 0.0 |

## 2. Lv3 Build & Damage Share (`16 seeds × 20m`)

| Profile | Tur | Fab | GenHex | Eng | Node | Raider% | Gunner% | Titan% | Turret% |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 14.41 | 0.95 | 5.40 | 1.64 | 0.88 | 12.1% | 0.0% | 0.0% | 87.9% |
| SwarmSiege | 0.00 | 17.87 | 5.37 | 0.00 | 0.98 | 25.5% | 69.7% | 4.9% | 0.0% |
| TempoHybrid | 8.10 | 12.06 | 4.49 | 1.46 | 1.41 | 12.5% | 61.9% | 2.2% | 23.4% |
| BorderBully | 8.08 | 5.50 | 4.40 | 0.81 | 0.39 | 13.2% | 40.2% | 1.8% | 44.7% |
| Opportunist | 5.13 | 10.41 | 4.51 | 0.82 | 0.63 | 28.5% | 46.4% | 1.7% | 23.4% |
| NodeSniper | 4.92 | 12.68 | 4.38 | 0.00 | 0.76 | 51.2% | 31.3% | 0.0% | 17.5% |
| GreedyTurtle | 18.14 | 4.43 | 7.76 | 0.00 | 1.98 | 4.5% | 23.0% | 2.8% | 69.7% |
| **ALL** | — | — | — | — | — | **21.6%** | **42.8%** | **2.3%** | **33.3%** |

## 3. Pacing, Ring Activity, Beacons & Mechanical Diagnostics

| Metric | Iter 12 (15m) | Iter 13 (15m) | Iter 13 (20m) | Target (Iter 13) |
| :--- | ---: | ---: | ---: | :--- |
| wall_sec | 84.41 s | 12.57 s | 21.71 s | — |
| pacing_lv2_med / p90 | 98s / 176s | 160s / 281s | 161s / 281s | `140–190s` (в цели) |
| pacing_lv3_med / p90 | 165s / 278s | 313s / 524s | 309s / 500s | `290–380s` (в цели) |
| pacing_hive_med | 100s | 122s | 113s | — |
| lv1_lifetime_med | 91s | 117s | 119s | — |
| PvP HQ kills/min (R1 / R2 / R3) | 0.18 / 0.29 / 2.00 | 0.78 / 0.66 / 0.59 | 0.74 / 0.63 / 0.73 | Ровная активность всех 3 колец |
| PvP Unit kills/min (R1 / R2 / R3) | 20.9 / 53.3 / 544.9 | 164.9 / 129.6 / 321.7 | 161.2 / 119.3 / 378.0 | — |
| Avg drones alive (R1 / R2 / R3) | 25.1 / 46.7 / 326.8 | 46.7 / 67.0 / 147.1 | 44.8 / 66.4 / 181.6 | — |
| HQ Death Causes (Drones / TurretDrop / Combo) | 62.1% / 15.7% / 22.2% | 35.7% / 38.0% / 26.3% | 33.2% / 39.3% / 27.4% | — |
| beacons_destroyed | — | 199 | 272 | — |
| beacon_contestants_avg | — | 5.86 | 5.71 | `>= 2.2–3.0` (перевыполнено) |
| beacon_ttk_med_sec | — | 56.9 s | 57.4 s | `>= 20–30 s` (перевыполнено) |
| turret_starvation_pct | 0.10% | 0.74% | 0.64% | — |
| avg_nodes_per_lv3_base | 1.29 | 0.75 | 1.06 | `0.4–0.9` (15m: 0.75; 20m завышено Черепахой 1.98) |
| cross_ring_kills | 45 | 18 | 28 | Снижение |
| cross_ring_by_pair (r2->r1 / r3->r2 / r3->r1) | 12 / 21 / 12 | 9 / 8 / 1 | 14 / 13 / 1 | `r3->r1` упал `12 -> 1` |
| cross_ring_victim (home_ring / ventured_out) | — | 7 / 11 | 7 / 21 | 75% смертей (20m) — жертва сама вышла в старшее кольцо |
| cross_ring_by_cause (drones / turret+combo) | 15 / 30 | 2 / 16 | 4 / 24 | — |
| pressure_field_drone_deaths | 4688 | 1912 | 2823 | — |
| bfs_cascade_loss_pct | 7.50% | 7.29% | 7.44% | — |
| repair_save_rate / energy_share | 3.2% / 3.92% | 5.3% / 4.43% | 4.9% / 4.24% | — |
| escape_tp_success / lv3_ok | 43.5% / 32.2% | 57.0% / 42.1% | 57.7% / 44.8% | — |
| score_share (drones / modules / hq / pve) | 6.7% / 47.4% / 30.0% / 15.9% | 9.1% / 46.3% / 30.5% / 14.1% | 9.2% / 48.3% / 29.3% / 13.2% | — |
| factories/engines destr/min | 30.74 / 6.98 | 16.60 / 1.91 | 19.00 / 2.05 | — |
| los_redirected_shots_pct | 28.7% | 20.4% | 21.1% | — |

## 4. Kill Matrix (Iter 13 — `20m`, rows = killer, cols = victim)

| Killer \ Victim | Turret | Swarm | Tempo | Border | Oppor | NodeS | Greedy |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| TurretDropper | 16 | 31 | 23 | 17 | 25 | 22 | 3 |
| SwarmSiege | 19 | 23 | 21 | 8 | 13 | 21 | 9 |
| TempoHybrid | 16 | 35 | 5 | 11 | 13 | 20 | 1 |
| BorderBully | 9 | 37 | 6 | 8 | 14 | 13 | 1 |
| Opportunist | 2 | 15 | 7 | 8 | 9 | 8 | 2 |
| NodeSniper | 7 | 32 | 7 | 6 | 10 | 3 | 2 |
| GreedyTurtle | 10 | 21 | 15 | 10 | 18 | 13 | 1 |
