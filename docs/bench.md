# Benchmarks

100000 items per dataset, 2000 queries per row, fanout 16 (R-trees), 8 items per cell (grid), 8 per bucket (k-d tree). Times are wall clock on one thread; node accesses count nodes, cells or buckets opened. Window queries are squares centred on data items; selectivity is the window's share of the unit square. Every time and rate is the median of 3 run(s).

## uniform (points uniform in the unit square)

| structure | build ms | inserts/s | deletes/s |
|---|---:|---:|---:|
| R*-tree | 410.1 | 243815 | 982924 |
| Quadratic | 101.9 | 981496 | 886766 |
| Linear | 84.2 | 1187705 | 429005 |
| STR | 29.5 | static | static |
| Hilbert | 32.3 | static | static |
| Grid | 17.8 | 5612412 | 4499209 |
| k-d tree | 26.8 | static | static |

| query | R*-tree | Quadratic | Linear | STR | Hilbert | Grid | k-d tree |
|---|---:|---:|---:|---:|---:|---:|---:|
| window 0.01% | 2.3 µs / 8.2 | 3.5 µs / 18.1 | 7.0 µs / 48.1 | 2.0 µs / 8.1 | 1.8 µs / 9.2 | 2.2 µs / 4.4 | 2.2 µs / 25.4 |
| window 0.1% | 6.6 µs / 21.5 | 9.1 µs / 43.4 | 13.9 µs / 77.7 | 5.6 µs / 18.0 | 5.5 µs / 19.7 | 7.5 µs / 19.9 | 5.1 µs / 70.3 |
| window 1% | 35.2 µs / 117.8 | 42.1 µs / 177.1 | 50.9 µs / 224.2 | 30.3 µs / 87.0 | 29.3 µs / 90.1 | 48.4 µs / 138.5 | 26.1 µs / 396.4 |
| 1-NN | 2.9 µs / 5.8 | 4.2 µs / 11.3 | 10.4 µs / 40.1 | 2.9 µs / 6.2 | 3.0 µs / 7.0 | 6.2 µs / 5.3 | 1.9 µs / 17.0 |
| 10-NN | 4.7 µs / 8.4 | 7.7 µs / 18.8 | 15.9 µs / 49.3 | 4.2 µs / 8.4 | 4.8 µs / 9.4 | 10.1 µs / 8.9 | 4.1 µs / 25.9 |
| 100-NN | 15.3 µs / 22.5 | 24.7 µs / 47.1 | 38.6 µs / 81.4 | 14.0 µs / 19.0 | 14.3 µs / 20.6 | 25.9 µs / 27.4 | 15.2 µs / 73.3 |

Each cell: mean latency / mean node accesses per query.

## clustered (points in 24 Gaussian blobs)

| structure | build ms | inserts/s | deletes/s |
|---|---:|---:|---:|
| R*-tree | 426.0 | 234754 | 915247 |
| Quadratic | 98.0 | 1020365 | 855805 |
| Linear | 83.7 | 1195136 | 579627 |
| STR | 27.6 | static | static |
| Hilbert | 32.8 | static | static |
| Grid | 14.0 | 7153883 | 2280977 |
| k-d tree | 27.3 | static | static |

| query | R*-tree | Quadratic | Linear | STR | Hilbert | Grid | k-d tree |
|---|---:|---:|---:|---:|---:|---:|---:|
| window 0.01% | 9.3 µs / 29.9 | 11.7 µs / 49.0 | 15.1 µs / 78.0 | 8.3 µs / 27.4 | 7.6 µs / 26.2 | 13.9 µs / 5.0 | 6.9 µs / 95.8 |
| window 0.1% | 44.1 µs / 140.5 | 48.7 µs / 178.8 | 54.2 µs / 211.7 | 40.3 µs / 108.3 | 38.8 µs / 106.5 | 61.8 µs / 24.2 | 31.6 µs / 475.7 |
| window 1% | 142.3 µs / 432.0 | 149.7 µs / 478.2 | 153.3 µs / 508.3 | 127.3 µs / 314.1 | 125.9 µs / 310.8 | 202.9 µs / 177.1 | 105.2 µs / 1491.2 |
| 1-NN | 2.8 µs / 6.0 | 3.4 µs / 8.2 | 6.1 µs / 19.5 | 3.6 µs / 9.8 | 3.2 µs / 7.6 | 62.1 µs / 167.4 | 2.3 µs / 20.7 |
| 10-NN | 4.5 µs / 10.4 | 6.4 µs / 16.3 | 10.5 µs / 30.7 | 5.9 µs / 14.2 | 4.8 µs / 10.7 | 104.6 µs / 209.9 | 4.9 µs / 35.7 |
| 100-NN | 15.3 µs / 24.8 | 21.7 µs / 42.8 | 29.2 µs / 62.6 | 19.0 µs / 27.6 | 15.6 µs / 22.7 | 234.3 µs / 300.3 | 16.4 µs / 83.9 |

Each cell: mean latency / mean node accesses per query.

## skewed (points with x = u^3, y = v^3)

| structure | build ms | inserts/s | deletes/s |
|---|---:|---:|---:|
| R*-tree | 412.3 | 242542 | 925243 |
| Quadratic | 101.3 | 987633 | 885423 |
| Linear | 82.8 | 1208352 | 429284 |
| STR | 27.0 | static | static |
| Hilbert | 29.4 | static | static |
| Grid | 13.9 | 7190232 | 1511954 |
| k-d tree | 26.2 | static | static |

| query | R*-tree | Quadratic | Linear | STR | Hilbert | Grid | k-d tree |
|---|---:|---:|---:|---:|---:|---:|---:|
| window 0.01% | 10.5 µs / 35.7 | 16.2 µs / 77.7 | 20.8 µs / 117.3 | 10.0 µs / 30.1 | 8.9 µs / 26.8 | 12.8 µs / 3.7 | 8.1 µs / 108.4 |
| window 0.1% | 41.4 µs / 125.3 | 50.2 µs / 199.2 | 58.7 µs / 256.0 | 37.7 µs / 96.9 | 35.3 µs / 90.4 | 48.5 µs / 15.9 | 30.5 µs / 415.0 |
| window 1% | 167.9 µs / 449.1 | 185.8 µs / 590.5 | 196.9 µs / 666.6 | 153.1 µs / 327.7 | 145.3 µs / 316.5 | 203.1 µs / 105.4 | 125.5 µs / 1510.8 |
| 1-NN | 2.8 µs / 6.1 | 4.1 µs / 10.7 | 8.5 µs / 33.6 | 2.9 µs / 6.2 | 3.0 µs / 6.7 | 6.7 µs / 6.7 | 2.0 µs / 17.1 |
| 10-NN | 4.5 µs / 8.7 | 6.8 µs / 16.4 | 13.4 µs / 41.7 | 4.1 µs / 8.5 | 4.1 µs / 9.0 | 9.5 µs / 15.3 | 3.8 µs / 25.8 |
| 100-NN | 14.5 µs / 23.0 | 22.8 µs / 41.5 | 34.8 µs / 76.7 | 14.0 µs / 19.7 | 13.9 µs / 20.1 | 30.9 µs / 74.8 | 15.3 µs / 73.5 |

Each cell: mean latency / mean node accesses per query.

## roads (line-segment boxes of a synthetic road network)

| structure | build ms | inserts/s | deletes/s |
|---|---:|---:|---:|
| R*-tree | 470.2 | 212691 | 809502 |
| Quadratic | 100.0 | 1000313 | 780368 |
| Linear | 86.5 | 1156587 | 575456 |
| STR | 28.5 | static | static |
| Hilbert | 29.9 | static | static |
| Grid | 16.6 | 6028361 | 2597313 |
| k-d tree | 26.2 | static | static |

| query | R*-tree | Quadratic | Linear | STR | Hilbert | Grid | k-d tree |
|---|---:|---:|---:|---:|---:|---:|---:|
| window 0.01% | 4.4 µs / 15.4 | 5.6 µs / 25.3 | 7.7 µs / 38.1 | 4.0 µs / 13.9 | 3.6 µs / 14.4 | 5.9 µs / 4.7 | 3.6 µs / 47.6 |
| window 0.1% | 13.6 µs / 45.0 | 15.3 µs / 59.7 | 17.6 µs / 75.9 | 12.3 µs / 36.1 | 11.8 µs / 36.3 | 21.4 µs / 21.7 | 10.0 µs / 150.6 |
| window 1% | 56.2 µs / 177.2 | 58.2 µs / 207.4 | 62.8 µs / 231.7 | 50.3 µs / 133.5 | 48.1 µs / 132.1 | 97.5 µs / 155.3 | 40.8 µs / 609.0 |
| 1-NN | 3.4 µs / 6.6 | 4.6 µs / 12.0 | 6.1 µs / 19.4 | 3.2 µs / 7.8 | 3.4 µs / 7.9 | 11.4 µs / 24.0 | 2.3 µs / 19.9 |
| 10-NN | 4.8 µs / 9.0 | 7.2 µs / 16.0 | 9.3 µs / 24.2 | 5.0 µs / 9.8 | 4.9 µs / 9.9 | 17.8 µs / 29.4 | 4.4 µs / 28.0 |
| 100-NN | 15.8 µs / 22.5 | 20.5 µs / 34.1 | 24.8 µs / 46.7 | 16.2 µs / 21.1 | 15.3 µs / 20.6 | 48.8 µs / 59.8 | 15.9 µs / 74.4 |

Each cell: mean latency / mean node accesses per query.

