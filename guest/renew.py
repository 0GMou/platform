#!/usr/bin/python3
# A machine that comes from one that was kept still has the cards and the key of the learner of that one.
# This puts its own in the settings of the system, for its next start.
import json, os, re, stat

SIZE_LIMIT = 1024 * 1024
changes = json.loads(os.environ["CHANGES"])


def written(hardware):
    return ":".join(re.findall("..", hardware)).lower().encode()


cards = {written(old): written(new) for old, new in changes["cards"]}
old_key, new_key = (key.encode() for key in changes["keys"])


def own_card(found):
    new = cards[found[0].lower()]
    return new.upper() if found[0].isupper() else new


for top in changes["folders"]:
    for folder, _, names in os.walk(os.path.expanduser(top)):
        for name in names:
            path = os.path.join(folder, name)
            facts = os.lstat(path)
            if not stat.S_ISREG(facts.st_mode) or facts.st_size > SIZE_LIMIT:
                continue
            with open(path, "rb") as file:
                content = file.read()
            own = content.replace(old_key, new_key)
            if cards:
                own = re.sub(b"|".join(cards), own_card, own, flags=re.IGNORECASE)
            if own != content:
                # In the same file, to keep its owner, its permissions and its label.
                with open(path, "r+b") as file:
                    file.write(own)
                    file.truncate()
