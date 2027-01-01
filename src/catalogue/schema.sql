CREATE TABLE IF NOT EXISTS listings(key TEXT PRIMARY KEY, updated INTEGER, contents TEXT, checked INTEGER DEFAULT 0);
CREATE TABLE IF NOT EXISTS state(key TEXT PRIMARY KEY, value INTEGER);
CREATE TABLE IF NOT EXISTS scans(
    id INTEGER PRIMARY KEY, identity TEXT UNIQUE NOT NULL, path TEXT NOT NULL,
    name TEXT, folded TEXT, location TEXT, model TEXT, detector TEXT, sample TEXT,
    acquired INTEGER, modified INTEGER, exposure REAL, images INTEGER, triggers INTEGER, total INTEGER,
    energy REAL, photon REAL, distance REAL, x REAL, y REAL, kappa REAL, phi REAL, omega REAL, step REAL,
    wavelength REAL, pitch_x REAL, pitch_y REAL, frame_time REAL, collected INTEGER, written INTEGER,
    manual INTEGER, indexed INTEGER, pending INTEGER, proposal TEXT, beamline TEXT, proposal_folded TEXT, energy_source TEXT
);
CREATE INDEX IF NOT EXISTS by_modified ON scans(modified);
CREATE INDEX IF NOT EXISTS by_date ON scans(acquired);
CREATE INDEX IF NOT EXISTS by_filename ON scans(folded);
CREATE INDEX IF NOT EXISTS by_time ON scans(exposure);
CREATE INDEX IF NOT EXISTS by_total ON scans(total);
CREATE INDEX IF NOT EXISTS by_images ON scans(images);
CREATE INDEX IF NOT EXISTS by_triggers ON scans(triggers);
CREATE INDEX IF NOT EXISTS by_energy ON scans(energy);
CREATE INDEX IF NOT EXISTS by_distance ON scans(distance);
CREATE INDEX IF NOT EXISTS by_kappa ON scans(kappa);
CREATE INDEX IF NOT EXISTS by_phi ON scans(phi);
CREATE INDEX IF NOT EXISTS by_proposal ON scans(proposal, acquired);
CREATE VIRTUAL TABLE IF NOT EXISTS names USING fts5(folded, content='scans', content_rowid='id', tokenize='trigram', detail=none);
CREATE TRIGGER IF NOT EXISTS added AFTER INSERT ON scans BEGIN
    INSERT INTO names(rowid, folded) VALUES(new.id,new.folded);
    INSERT INTO state VALUES('generation',1) ON CONFLICT DO UPDATE SET value=value+1;
END;
CREATE TRIGGER IF NOT EXISTS removed AFTER DELETE ON scans BEGIN
    INSERT INTO names(names,rowid,folded) VALUES('delete',old.id,old.folded);
END;
PRAGMA user_version=1;
CREATE VIRTUAL TABLE IF NOT EXISTS words USING fts5(location, detector, sample, proposal_folded, beamline,
    content='scans',content_rowid='id',tokenize='trigram',detail=none);
CREATE TRIGGER IF NOT EXISTS words_added AFTER INSERT ON scans BEGIN
    INSERT INTO words(rowid,location,detector,sample,proposal_folded,beamline)
    VALUES(new.id,new.location,new.detector,new.sample,new.proposal_folded,new.beamline);
END;
CREATE TRIGGER IF NOT EXISTS words_removed AFTER DELETE ON scans BEGIN
    INSERT INTO words(words,rowid,location,detector,sample,proposal_folded,beamline)
    VALUES('delete',old.id,old.location,old.detector,old.sample,old.proposal_folded,old.beamline);
END;
CREATE INDEX IF NOT EXISTS by_detector ON scans(model,proposal);
