-- Two plain characters for the database tests of the zone (the "database tests" job of acceptance.yml).
-- The tests of crates/zone/src/itest*.rs copy the first character of character_data, or the first two,
-- into scratch tables and set there what they need (class, level, GM, bind point, position).
INSERT INTO account (id, name, status) VALUES
  (900001, 'zzacceptone', 0),
  (900002, 'zzaccepttwo', 0);
INSERT INTO character_data (id, account_id, name, zone_id, race, class, level, exp_enabled, cur_hp, xtargets) VALUES
  (900001, 900001, 'Zzacceptone', 2, 1, 1, 20, 1, 100, 5),
  (900002, 900002, 'Zzaccepttwo', 2, 1, 1, 20, 1, 100, 5);
