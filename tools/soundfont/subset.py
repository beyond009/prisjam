#!/usr/bin/env python3
"""Cut a SoundFont (.sf2) down to some of its presets: the samples, instruments and zones they use
are kept, renumbered, and nothing else. Used to make the small sound set built into Prisjam from
GeneralUser GS (whose licence allows repackaging it).

    subset.py IN.sf2 OUT.sf2 BANK:PRESET [BANK:PRESET ...]
    subset.py IN.sf2 --list          # every preset: bank, preset, name
"""
import struct
import sys


def chunks(data, start, end):
    """(id, payload start, payload end) of the RIFF chunks between start and end."""
    at = start
    while at + 8 <= end:
        cid = data[at:at + 4].decode("latin-1")
        size = struct.unpack_from("<I", data, at + 4)[0]
        yield cid, at + 8, at + 8 + size
        at += 8 + size + (size & 1)


def read(path):
    data = open(path, "rb").read()
    assert data[:4] == b"RIFF" and data[8:12] == b"sfbk", "not a SoundFont"
    parts = {}
    for cid, a, b in chunks(data, 12, len(data)):
        if cid == "LIST":
            kind = data[a:a + 4].decode()
            parts[kind] = {c: data[x:y] for c, x, y in chunks(data, a + 4, b)}
    return parts


def records(blob, size, fmt):
    return [struct.unpack_from(fmt, blob, i * size) for i in range(len(blob) // size)]


PHDR, PBAG, MOD, GEN, INST, SHDR = "<20sHHHIII", "<HH", "<HHhHH", "<HH", "<20sH", "<20sIIIIIBbHH"
SZ = {PHDR: 38, PBAG: 4, MOD: 10, GEN: 4, INST: 22, SHDR: 46}


def name(b):
    return b.split(b"\0")[0].decode("latin-1")


def main():
    src = sys.argv[1]
    sf = read(src)
    p = sf["pdta"]
    phdr = records(p["phdr"], 38, PHDR)
    if sys.argv[2] == "--list":
        for r in phdr[:-1]:
            print(f"{r[2]}:{r[1]}\t{name(r[0])}")
        return
    out_path = sys.argv[2]
    want = [tuple(int(x) for x in a.split(":")) for a in sys.argv[3:]]
    pbag = records(p["pbag"], 4, PBAG)
    pmod = records(p["pmod"], 10, MOD)
    pgen = records(p["pgen"], 4, GEN)
    inst = records(p["inst"], 22, INST)
    ibag = records(p["ibag"], 4, PBAG)
    imod = records(p["imod"], 10, MOD)
    igen = records(p["igen"], 4, GEN)
    shdr = records(p["shdr"], 46, SHDR)
    smpl = sf["sdta"]["smpl"]

    presets = [i for i, r in enumerate(phdr[:-1]) if (r[2], r[1]) in want]
    missing = set(want) - {(phdr[i][2], phdr[i][1]) for i in presets}
    assert not missing, f"no such presets: {missing}"

    # instruments the presets use, then samples the instruments use (and their stereo partners)
    used_inst = []
    for i in presets:
        for bag in range(phdr[i][3], phdr[i + 1][3]):
            for g in range(pbag[bag][0], pbag[bag + 1][0]):
                if pgen[g][0] == 41 and pgen[g][1] not in used_inst:
                    used_inst.append(pgen[g][1])
    used_smp = []
    for k in used_inst:
        for bag in range(inst[k][1], inst[k + 1][1]):
            for g in range(ibag[bag][0], ibag[bag + 1][0]):
                if igen[g][0] == 53 and igen[g][1] not in used_smp:
                    used_smp.append(igen[g][1])
    changed = True
    while changed:
        changed = False
        for s in list(used_smp):
            link, kind = shdr[s][8], shdr[s][9]
            if kind in (2, 4) and link < len(shdr) - 1 and link not in used_smp:
                used_smp.append(link)
                changed = True
    inst_map = {old: new for new, old in enumerate(used_inst)}
    smp_map = {old: new for new, old in enumerate(used_smp)}

    # samples: copied with 46 zero frames after each, as the format asks
    new_smpl = bytearray()
    new_shdr = []
    for old in used_smp:
        nm, start, end, ls, le, rate, pitch, corr, link, kind = shdr[old]
        base = len(new_smpl) // 2
        new_smpl += smpl[start * 2:end * 2] + b"\0" * 92
        new_shdr.append((nm, base, base + end - start, base + ls - start, base + le - start, rate, pitch, corr,
                         smp_map.get(link, 0), kind))
    new_shdr.append((b"EOS", 0, 0, 0, 0, 0, 0, 0, 0, 0))

    # instruments with their zones
    n_inst, n_ibag, n_imod, n_igen = [], [], [], []
    for old in used_inst:
        n_inst.append((inst[old][0], len(n_ibag)))
        for bag in range(inst[old][1], inst[old + 1][1]):
            n_ibag.append((len(n_igen), len(n_imod)))
            n_imod += imod[ibag[bag][1]:ibag[bag + 1][1]]
            for g in range(ibag[bag][0], ibag[bag + 1][0]):
                op, amt = igen[g]
                n_igen.append((op, smp_map[amt] if op == 53 else amt))
    n_inst.append((b"EOI", len(n_ibag)))
    n_ibag.append((len(n_igen), len(n_imod)))
    n_imod.append((0, 0, 0, 0, 0))
    n_igen.append((0, 0))

    # presets with their zones
    n_phdr, n_pbag, n_pmod, n_pgen = [], [], [], []
    for i in presets:
        r = phdr[i]
        n_phdr.append((r[0], r[1], r[2], len(n_pbag), r[4], r[5], r[6]))
        for bag in range(r[3], phdr[i + 1][3]):
            n_pbag.append((len(n_pgen), len(n_pmod)))
            n_pmod += pmod[pbag[bag][1]:pbag[bag + 1][1]]
            for g in range(pbag[bag][0], pbag[bag + 1][0]):
                op, amt = pgen[g]
                n_pgen.append((op, inst_map[amt] if op == 41 else amt))
    n_phdr.append((b"EOP", 0, 0, len(n_pbag), 0, 0, 0))
    n_pbag.append((len(n_pgen), len(n_pmod)))
    n_pmod.append((0, 0, 0, 0, 0))
    n_pgen.append((0, 0))

    def pack(fmt, rows):
        return b"".join(struct.pack(fmt, *r) for r in rows)

    def chunk(cid, payload):
        return cid.encode() + struct.pack("<I", len(payload)) + payload + (b"\0" if len(payload) & 1 else b"")

    def lst(kind, body):
        return chunk("LIST", kind.encode() + body)

    info = b"".join(chunk(c, v) for c, v in sf["INFO"].items() if c in ("ifil", "isng", "INAM", "ICOP", "IENG", "ICMT"))
    info = info.replace(b"INAM", b"INAM", 1)
    pdta = b"".join([
        chunk("phdr", pack(PHDR, n_phdr)), chunk("pbag", pack(PBAG, n_pbag)), chunk("pmod", pack(MOD, n_pmod)),
        chunk("pgen", pack(GEN, n_pgen)), chunk("inst", pack(INST, n_inst)), chunk("ibag", pack(PBAG, n_ibag)),
        chunk("imod", pack(MOD, n_imod)), chunk("igen", pack(GEN, n_igen)), chunk("shdr", pack(SHDR, new_shdr)),
    ])
    body = b"sfbk" + lst("INFO", info) + lst("sdta", chunk("smpl", bytes(new_smpl))) + lst("pdta", pdta)
    open(out_path, "wb").write(b"RIFF" + struct.pack("<I", len(body)) + body)
    print(f"{len(presets)} presets, {len(used_inst)} instruments, {len(used_smp)} samples, "
          f"{len(new_smpl) / 1e6:.1f} MB of samples")


if __name__ == "__main__":
    main()
