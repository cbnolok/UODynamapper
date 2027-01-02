"""Folders, colour and clip loading, shared by every script of the kit. sRGB values 0..1 unless a name says linear."""
import json, os, re, time, zipfile, zlib
from collections import namedtuple
from pathlib import Path
import numpy as np
from PIL import Image
from scipy import ndimage

KIT = Path(__file__).resolve().parent
DATA, WORK = KIT / 'data', KIT / 'work'
WEIGHTS = Path(os.environ.get('KIT_WEIGHTS') or KIT / 'weights')      # the only setting taken from outside the kit
TRUTH, REAL = DATA / 'truth', DATA / 'frames'
MAPS = WORK / 'maps'
# Nothing of the kit may load code or files from the network while it runs. Without this, bitsandbytes fetches a compiled library from Hugging Face when it is imported.
os.environ.update(HF_HUB_OFFLINE='1', HF_HUB_DISABLE_TELEMETRY='1', HF_HOME=str(WORK / 'hf'))

VIEWS = (3, 4, 5, 6, 7)                       # facings in the files; the other three are mirrored in the game
GROUND = (96, 104, 72)                        # colour behind the sprites on every sheet
LUMA = np.array([0.2126, 0.7152, 0.0722])
SOLID = 128                                   # alpha from which a texel counts as part of the body
TUNING = ('brute', 'pinto')                   # rendered bodies for choosing settings
JUDGING = ('yeti', 'villager', 'bull', 'fox', 'hydra', 'tyrant')      # rendered bodies for the final figures
DEV = ('ogre', 'lizardman', 'horse', 'daemon', 'human')               # real creatures for choosing settings
HELD = ('orc', 'troll', 'ettin', 'lich', 'bear', 'wolf', 'cow', 'dragon', 'gargoyle4', 'wyrm', 'humanf')
PEOPLE = ('human', 'humanf')

PAUSE = KIT / 'PAUSE'
PAUSE_LIMIT_S = 4 * 3600
PAUSE_POLL_S = 3

MIN_TEXELS = 64                               # a smaller body may honestly have one value everywhere
NO_LENGTH, NO_LENGTH_SHARE = 1e-3, 0.01       # a normal shorter than this has no direction; share of the body's texels where that is tolerated
NO_SPREAD, ONE_COLOUR = 1e-3, 16              # a map that varies less than this over a body is empty, unless the frame itself varies by less than so many levels of 255

Frame = namedtuple('Frame', 'slot im pivot png')      # im: RGBA uint8; pivot: ground point in the frame, x y; png: path inside the clip


def wait_if_paused():
    """Wait while a file (or link) named PAUSE is in the kit folder. If it names a process ("pid 123"), only while that process lives."""
    t = time.time(); told = False
    while PAUSE.exists() and time.time() - t < PAUSE_LIMIT_S:
        try:
            m = re.search(r'pid\s*[=:]?\s*(\d+)', PAUSE.read_text())
        except OSError:
            return
        if m and Path('/proc').exists() and not Path('/proc', m.group(1)).exists():
            return
        if not told: print(f'waiting: there is a file {PAUSE}. Delete it to go on; after {PAUSE_LIMIT_S // 3600} hours the script goes on by itself.', flush=True); told = True
        time.sleep(PAUSE_POLL_S)


def to_linear(c):
    return np.where(c <= 0.04045, c / 12.92, ((np.maximum(c, 0) + 0.055) / 1.055) ** 2.4)


def to_srgb(l):
    l = np.clip(l, 0, 1)
    return np.where(l <= 0.0031308, l * 12.92, 1.055 * l ** (1 / 2.4) - 0.055)


def clip_dir(clip):
    for root in (TRUTH / 'frames', REAL):
        if (root / clip / 'manifest.json').exists():
            return root / clip
    raise SystemExit(f'no clip {clip} in data/truth/frames or data/frames')


def all_clips():
    return sorted(p.parent.name for root in (TRUTH / 'frames', REAL) for p in root.glob('*/manifest.json'))


def load_clip(clip, root=None):
    """{facing: [Frame]}, frames in playing order. root: another folder of clips than those of data/"""
    d = Path(root) / clip if root else clip_dir(clip); out = {}
    for v in json.loads((d / 'manifest.json').read_text())['views']:
        out[v['direction']] = [Frame(s['slot'], np.asarray(Image.open(d / s['png']).convert('RGBA')), np.subtract(s['anchor_px'], v['offset_px']).astype(int), s['png'])
                               for s in v['slots'] if s['status'] == 'present']
    return out


def nblur(x, w, sigma):
    """Gaussian blur of a map x under the weight w: nothing from outside the silhouette comes in."""
    return ndimage.gaussian_filter(np.where(w, x, 0).astype(float), sigma) / np.maximum(ndimage.gaussian_filter(w.astype(float), sigma), 1e-6)


def unit(n):
    return n / np.maximum(np.linalg.norm(n, axis=-1, keepdims=True), 1e-9)


def on_ground(rgb, alpha):
    """Colour 0..1 over the ground colour, as uint8"""
    a = alpha[..., None]
    return (np.clip(rgb * a + np.array(GROUND) / 255 * (1 - a), 0, 1) * 255 + 0.5).astype(np.uint8)


def read_maps(path):
    """{name: HxWx3} of one stored file. A damaged file ends the program and is named."""
    try:
        with np.load(path) as z:
            return {k: z[k].astype(np.float32) for k in z.files}
    except (OSError, ValueError, EOFError, KeyError, zipfile.BadZipFile, zlib.error) as e:
        raise SystemExit(f'{path} is damaged ({type(e).__name__}). Repeat the models/run.py command of this run: it finds damaged maps and makes them again.')


def load_map(tag, clip, png, name):
    """A stored map of a run, HxWx3, or None. png as in Frame.png"""
    p = (MAPS / tag / clip / png).with_suffix('.npz')
    return read_maps(p).get(name) if p.exists() else None


def map_fault(name, m, im):
    """What is wrong with a map of the frame im, in words, or None. Finds what a computing fault leaves behind: no numbers, zeros, one value everywhere."""
    if m.shape[:2] != im.shape[:2]: return f'is {m.shape[1]}x{m.shape[0]}, but the frame is {im.shape[1]}x{im.shape[0]}'
    if not np.isfinite(m).all(): return 'holds values that are not numbers'
    solid = im[..., 3] >= SOLID; v = m[solid]
    if len(v) < MIN_TEXELS: return None
    if name == 'normal' and (np.linalg.norm(v, axis=-1) < NO_LENGTH).mean() > NO_LENGTH_SHARE: return 'holds normals of length 0'
    if np.ptp(v, 0).max() < NO_SPREAD and np.ptp(im[solid][:, :3], 0).max() >= ONE_COLOUR: return 'has the same value everywhere'
    return None


def map_names(tag):
    """Names of the maps that a run holds"""
    run_config(tag); p = next((MAPS / tag).rglob('*.npz'), None)
    if p is None: raise SystemExit(f'the run {tag} in work/maps holds no maps yet')
    return sorted(read_maps(p))


def movement(clip):
    """'stand' or 'walk' of an Enhanced clip, None for its other actions and for Classic clips. For people the numbers are others: their 22 is a fall."""
    family, name, act = clip.split('-'); return None if family != 'ec' else dict(zip(('4', '0') if name in PEOPLE else ('25', '22'), ('stand', 'walk'))).get(act)


def check_tag(tag):
    """choose.py gives + and : a meaning, so a tag must not hold them"""
    if not re.fullmatch(r'[A-Za-z0-9][A-Za-z0-9._-]*', tag): raise SystemExit(f'the tag {tag!r} is not possible: letters, digits, dot, minus and underscore only')
    return tag


def run_config(tag):
    p = MAPS / tag / 'config.json'
    if not p.exists():
        raise SystemExit(f'no run {tag} in work/maps')
    return json.loads(p.read_text())


def model_settings(tag):
    return json.loads((KIT / 'models/settings.json').read_text()).get(run_config(tag)['model'], {})


def signs_of(tag):
    """Factors for a run's normals: x right, y up, z to the viewer, and x and y stretched where the network's maps are too flat. None when nobody has found the axes yet"""
    f = MAPS / tag / 'signs.json'; m = model_settings(tag); s = run_config(tag).get('signs') or m.get('signs')
    return np.array(json.loads(f.read_text())) if f.exists() else s and np.array(s) * (m.get('stretch', 1), m.get('stretch', 1), 1)


def save_png(path, array):
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(array).save(path, compress_level=1)
