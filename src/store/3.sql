-- The disks that the learner uses in place of those that a certification would download. They are files
-- of this computer, so the copies of the data do not have them.
CREATE TABLE own_images (
    certification TEXT NOT NULL,
    image TEXT NOT NULL,
    path TEXT NOT NULL,
    format TEXT NOT NULL,
    checksum TEXT NOT NULL,
    -- Bytes of the file, and of the disk that it has inside.
    size INTEGER NOT NULL,
    disk INTEGER NOT NULL,
    PRIMARY KEY (certification, image)
) STRICT;
