"""One small class per network, all with the same interface:

    net = load('lotus', device='cuda', dtype='bf16')
    maps = net(pictures, **args)      # pictures: list of HxWx3 sRGB 0..1, all of one size; maps: {name: NxHxWx3 float32}

Names of maps: normal (raw axes of the network, see settings.json), albedo (paint), shading, residual, orm, diffuse.
net.box = (y0, y1, x0, x1) in cells of 8 pixels limits the decoding to that part; the rest of the map is 0.
Written after the authors' pipelines, without their loaders. Weights are read from safetensors, or with weights_only=True; nothing uses trust_remote_code.

Run on a CPU with the real weights: all but the two marigold-v2 classes, whose text says what was tested."""
import importlib.util, json, sys
from pathlib import Path
import numpy as np
import torch
from safetensors.torch import load_file
from kitlib import KIT, WEIGHTS

DTYPES = {'fp32': torch.float32, 'fp16': torch.float16, 'bf16': torch.bfloat16}
CODE = KIT / 'models' / 'code'
CELL = 8


def pick_device(name='auto'):
    """ROCm cards are called cuda in PyTorch"""
    if name != 'auto': return name
    if torch.cuda.is_available(): return 'cuda'
    if torch.version.hip: raise SystemExit('This PyTorch is made for ROCm but sees no card. Run setup/check.py, or give --device cpu if that is what you want.')
    return 'cpu'


def config(path):
    return {k: v for k, v in json.loads(Path(path).read_text()).items() if k != '_name_or_path'}


def code(name, path):
    s = importlib.util.spec_from_file_location(name, path); m = importlib.util.module_from_spec(s); sys.modules[name] = m; s.loader.exec_module(m)
    return m


def fill(module, state, what):
    r = module.load_state_dict(state, strict=False, assign=True)
    if r.missing_keys or r.unexpected_keys:
        raise RuntimeError(f'{what}: weights do not fit, missing {r.missing_keys[:3]}, unexpected {r.unexpected_keys[:3]}')
    return module


class Net:
    gives, video = (), False                 # video: wants all frames of one walk, in order, in one call

    def __init__(self, device='cpu', dtype='bf16', vae_dtype=None):
        self.dev, self.dt, self.vdt = device, DTYPES[dtype], DTYPES[vae_dtype or dtype]
        self.fmt = torch.channels_last if device == 'cpu' else torch.contiguous_format; self.box = None

    def ready(self, module, dtype):
        flat = not any(isinstance(m, torch.nn.Conv3d) for m in module.modules())      # video networks have layers that know no channels_last
        return module.to(device=self.dev, dtype=dtype, memory_format=self.fmt if flat else torch.contiguous_format).eval().requires_grad_(False)

    def build(self, cls, cfg, weights, dtype=None):
        return self.ready(fill(cls.from_config(config(WEIGHTS / cfg)), load_file(str(WEIGHTS / weights)), weights), dtype or self.dt)

    def tensor(self, pics, dtype):
        """Pictures as N x 3 x H x W in -1..1"""
        return (torch.from_numpy(np.stack(pics)).permute(0, 3, 1, 2) * 2 - 1).to(device=self.dev, dtype=dtype)


class StableDiffusion2(Net):
    """What the networks built on Stable Diffusion 2 share: the picture encoder and decoder, and the stored text of an empty prompt."""

    def __init__(self, **k):
        super().__init__(**k)
        from diffusers import AutoencoderKL
        names = {'query': 'to_q', 'key': 'to_k', 'value': 'to_v', 'proj_attn': 'to_out.0'}; state = {}
        for key, v in load_file(str(WEIGHTS / 'sd21/vae/diffusion_pytorch_model.fp16.safetensors')).items():
            if 'attentions' in key:                                      # the file uses the old names of the attention layers
                key = '.'.join(names.get(p, p) for p in key.split('.')); v = v.squeeze() if v.ndim == 4 else v
            state[key] = v
        self.vae = self.ready(fill(AutoencoderKL.from_config(config(WEIGHTS / 'sd21/vae/config.json')), state, 'vae'), self.vdt)
        self.scale = self.vae.config.scaling_factor
        self.text = load_file(str(KIT / 'models/embeddings.safetensors'))

    def words(self, name, n):
        return self.text[name].to(device=self.dev, dtype=self.dt).expand(n, -1, -1)

    def encode(self, pics):
        return self.vae.encode(self.tensor(pics, self.vdt)).latent_dist.mode().to(self.dt) * self.scale

    def decode(self, z):
        H, W = z.shape[2:]; y0, y1, x0, x1 = self.box or (0, H, 0, W)
        y = self.vae.decode(z[:, :, y0:y1, x0:x1].to(self.vdt) / self.scale, return_dict=False)[0].float().permute(0, 2, 3, 1).cpu().numpy()
        if not self.box:
            return y
        out = np.zeros((len(z), H * CELL, W * CELL, 3), np.float32); out[:, y0 * CELL:y1 * CELL, x0 * CELL:x1 * CELL] = y
        return out

    def scheduler(self, path, **k):
        from diffusers import DDIMScheduler
        return DDIMScheduler.from_config(config(WEIGHTS / path), **k)


class Lotus(StableDiffusion2):
    """Lotus normal D v1.1: one step, no noise"""
    gives = ('normal',)

    def __init__(self, **k):
        super().__init__(**k)
        from diffusers import UNet2DConditionModel
        self.unet = self.build(UNet2DConditionModel, 'lotus/unet/config.json', 'lotus/unet/diffusion_pytorch_model.safetensors')

    @torch.inference_mode()
    def __call__(self, pics, **_):
        z = self.encode(pics); task = torch.tensor([[1., 0.]]); task = torch.cat([torch.sin(task), torch.cos(task)], -1).repeat(len(z), 1).to(device=self.dev, dtype=self.dt)
        x = self.unet(z, torch.tensor(999, device=self.dev), encoder_hidden_states=self.words('sd2_77', len(z)), class_labels=task, return_dict=False)[0]
        return {'normal': self.decode(x)}


class Yoso(StableDiffusion2):
    """StableNormal turbo (yoso-normal-v1-8-1): one step, no noise, a second network that reads the picture"""
    gives, folder, out = ('normal',), 'yoso', 'normal'

    def __init__(self, **k):
        super().__init__(**k)
        from diffusers import UNet2DConditionModel
        self.unet = self.build(UNet2DConditionModel, f'{self.folder}/unet/config.json', f'{self.folder}/unet/diffusion_pytorch_model.fp16.safetensors')
        self.reader = self.build(code('controlnetvae', CODE / 'yoso/controlnetvae.py').ControlNetVAEModel, f'{self.folder}/controlnet/config.json', f'{self.folder}/controlnet/diffusion_pytorch_model.fp16.safetensors')

    def prompt(self, n):
        return torch.zeros(n, 257, 1024, dtype=self.dt, device=self.dev)

    def start(self, z):
        return z

    @torch.inference_mode()
    def __call__(self, pics, **_):
        z = self.encode(pics); e = self.prompt(len(z))
        down, mid = self.reader(z, 0, encoder_hidden_states=e, conditioning_scale=1.0, guess_mode=False, return_dict=False)
        x = self.unet(self.start(z), 0, encoder_hidden_states=e, down_block_additional_residuals=down, mid_block_additional_residual=mid, return_dict=False)[0]
        return {self.out: self.decode(x)}


class Delight(Yoso):
    """StableDelight turbo (yoso-delight-v0-4-base): the picture without shine, sRGB. The light itself stays, so it can only be a step before another network.
    The same two networks as Yoso."""
    gives, folder, out = ('diffuse',), 'delight', 'diffuse'

    def prompt(self, n):
        return self.words('sd21_77', n)

    def start(self, z):
        return torch.zeros_like(z)

    def __call__(self, pics, **k):
        return {'diffuse': np.clip(super().__call__(pics, **k)['diffuse'] / 2 + 0.5, 0, 1)}


class SuperMat(StableDiffusion2):
    """SuperMat: paint (sRGB), and with orm=True roughness and metal. One step, no noise. Trained on single rendered objects."""
    gives = ('albedo',)

    def __init__(self, **k):
        super().__init__(**k)
        u = code('supermat_unet', CODE / 'supermat/supermat_unet_2d_condition.py').SuperMatUNet2DConditionModel.from_config(config(WEIGHTS / 'sd21/unet/config.json'))
        u.replicate(replicate_num=2, shared_blocks_lora=False)
        self.unet = self.ready(fill(u, load_file(str(WEIGHTS / 'supermat/supermat.fp16.safetensors')), 'supermat'), self.dt)
        self.steps = self.scheduler('sd21/scheduler/scheduler_config.json', timestep_spacing='trailing'); self.steps.set_timesteps(1)

    @torch.inference_mode()
    def __call__(self, pics, orm=False, **_):
        z = self.encode(pics); n = len(z); t = self.steps.timesteps[0]
        v = torch.cat(self.unet(z, t.to(self.dev), encoder_hidden_states=self.words('sd21_77', n), class_labels=None)[0], 0).float()
        x = self.steps.step(v, t, torch.zeros_like(v)).pred_original_sample; out = {'albedo': np.clip(self.decode(x[:n]) / 2 + 0.5, 0, 1)}
        if orm:
            out['orm'] = np.clip(self.decode(x[n:]) / 2 + 0.5, 0, 1)
        return out


class Marigold(StableDiffusion2):
    """Marigold v1.1. Starts from noise; the same noise is used for every frame, so that a walk does not flicker from it."""
    gives, folder, targets = ('albedo', 'shading'), 'marigold-iid-lighting', ('albedo', 'shading', 'residual')      # linear light: picture = albedo * shading + residual

    def __init__(self, **k):
        super().__init__(**k)
        from diffusers import UNet2DConditionModel
        self.unet = self.build(UNet2DConditionModel, f'{self.folder}/unet/config.json', f'{self.folder}/unet/diffusion_pytorch_model.fp16.safetensors')
        self.steps = self.scheduler(f'{self.folder}/scheduler/scheduler_config.json')

    @torch.inference_mode()
    def __call__(self, pics, steps=4, seed=0, **_):
        z = self.encode(pics); n = len(z); g = torch.Generator().manual_seed(int(seed))              # noise made on the CPU: the same on every machine
        x = torch.randn((1, 4 * len(self.targets)) + tuple(z.shape[2:]), generator=g).expand(n, -1, -1, -1).to(device=self.dev, dtype=self.dt)
        self.steps.set_timesteps(int(steps))
        for t in self.steps.timesteps:
            v = self.unet(torch.cat([z, x], 1), t.to(self.dev), encoder_hidden_states=self.words('sd2_short', n), return_dict=False)[0]
            x = self.steps.step(v.float(), t, x.float()).prev_sample.to(self.dt)
        out = {k: self.decode(x[:, 4 * i:4 * i + 4]) for i, k in enumerate(self.targets) if k in self.gives}
        return {k: v if k == 'normal' else np.clip(v / 2 + 0.5, 0, 1) for k, v in out.items()}


class MarigoldNormals(Marigold):
    """Marigold normals v1.1: the same code as Marigold IID Lighting with one map instead of three"""
    gives, folder, targets = ('normal',), 'marigold-normals', ('normal',)


class Lora(torch.nn.Module):
    """A linear layer with a low-rank addition. The rank equals the authors' lora_alpha, so the factor is 1."""

    def __init__(self, base, a, b):
        super().__init__()
        self.base = base; self.a, self.b = (torch.nn.Parameter(w, requires_grad=False) for w in (a, b))

    def forward(self, x):
        f = torch.nn.functional.linear
        return self.base(x) + f(f(x, self.a.to(x.dtype)), self.b.to(x.dtype))


def add_lora(module, state, prefix):
    """Puts the file's lora_A / lora_B pairs into the module. Returns how many layers changed."""
    ends = ('.lora_A.default.weight', '.lora_B.default.weight'); names = sorted(k[len(prefix):-len(ends[0])] for k in state if k.startswith(prefix) and k.endswith(ends[0]))
    for name in names:
        parent, _, leaf = name.rpartition('.'); parent = module.get_submodule(parent); base = getattr(parent, leaf) if not leaf.isdigit() else parent[int(leaf)]
        new = Lora(base, *(state[prefix + name + e] for e in ends))
        if leaf.isdigit(): parent[int(leaf)] = new
        else: setattr(parent, leaf, new)
    return len(names)


class MarigoldV2(Net):
    """Marigold V2 on Qwen-Image-Edit-2509 (20 billion parameters). One step.
    NOT run with its weights: they need about 43 GB of disk and a card. Only the whole path of loading and computing was run, on a CPU, with a tiny random network saved like the real files (quant=none).
    quant=nf4 (default) stores the network in 4 bits and needs bitsandbytes (make_env.sh --4bit) and a card; never run. The authors name 17 GB of memory at 1024 pixels.
    quant=offload keeps it in half precision in the main memory (over 45 GB free) and sends it block by block to the card: slow, but needs no bitsandbytes; never run. quant=none loads it whole.
    The authors draw the picture's code at random (seed 2025); here its mean is taken, so that a walk does not flicker from it."""
    task, base = None, 'qwen-image-edit-2509'
    STEP = 0.499                                      # the authors' single time step, 499 of 1000
    ACROSS = ('transformer_blocks.0.img_mod', 'proj_out')      # left out of the 4 bit storage, as the authors do

    def __init__(self, quant='nf4', **k):
        super().__init__(**k)
        from diffusers import AutoencoderKLQwenImage, BitsAndBytesConfig, QwenImageTransformer2DModel as T
        how = {} if quant != 'nf4' else dict(quantization_config=BitsAndBytesConfig(load_in_4bit=True, bnb_4bit_quant_type='nf4', bnb_4bit_compute_dtype=self.dt, llm_int8_skip_modules=list(self.ACROSS)), device_map={'': self.dev})
        net = T.from_pretrained(str(WEIGHTS / self.base / 'transformer'), torch_dtype=self.dt, use_safetensors=True, local_files_only=True, **how).eval()
        own = load_file(str(WEIGHTS / 'marigold-v2' / self.task / 'trainables.safetensors'))
        if quant == 'nf4':
            own = {k: v.to(self.dev) for k, v in own.items()}
        vae = AutoencoderKLQwenImage.from_pretrained(str(WEIGHTS / self.base / 'vae'), torch_dtype=self.dt, use_safetensors=True, local_files_only=True)
        words = [torch.load(WEIGHTS / 'marigold-v2/qwen_text_embeddings' / f'qwen_edit_2509_qwen_{self.words}_dummy512_{p}.pt', map_location='cpu', weights_only=True) for p in ('prompt_embeds', 'prompt_mask')]
        self.assemble(net, vae, own, *words)
        if quant == 'offload':
            net.enable_group_offload(onload_device=torch.device(self.dev), offload_device=torch.device('cpu'), offload_type='block_level', num_blocks_per_group=1, use_stream=True)

    def assemble(self, net, vae, own, embeds, mask):
        """Adds the task's own weights: low-rank additions to the network and a retrained decoder."""
        if not add_lora(net, own, 'Diffuser.'):
            raise RuntimeError('no low-rank weights found')
        r = vae.load_state_dict({k[4:]: v for k, v in own.items() if k.startswith('VAE.')}, strict=False)
        if r.unexpected_keys:
            raise RuntimeError(f'decoder: unexpected weights {r.unexpected_keys[:3]}')
        self.net, self.vae = net, vae.to(self.dev).eval(); self.embeds, self.mask = embeds.to(device=self.dev, dtype=self.dt), mask.to(self.dev)
        self.mean, self.std = (torch.tensor(q, device=self.dev, dtype=self.dt).view(1, -1, 1, 1) for q in (vae.config.latents_mean, vae.config.latents_std))

    @torch.inference_mode()
    def __call__(self, pics, **_):
        z = (self.vae.encode(self.tensor(pics, self.dt).unsqueeze(2)).latent_dist.mode()[:, :, 0] - self.mean) / self.std
        n, C, H, W = z.shape; x = z.view(n, C, H // 2, 2, W // 2, 2).permute(0, 2, 4, 1, 3, 5).reshape(n, H * W // 4, C * 4)
        x = x - self.net(hidden_states=x, timestep=torch.full((n,), self.STEP, device=self.dev, dtype=self.dt), encoder_hidden_states=self.embeds.expand(n, -1, -1), encoder_hidden_states_mask=self.mask.expand(n, -1), img_shapes=[[(1, H // 2, W // 2)]] * n, return_dict=False)[0]
        z = x.view(n, H // 2, W // 2, C, 2, 2).permute(0, 3, 1, 4, 2, 5).reshape(n, C, H, W)
        y = self.vae.decode((z * self.std + self.mean).unsqueeze(2), return_dict=False)[0][:, :, 0].float().permute(0, 2, 3, 1).cpu().numpy()
        return self.finish(y)


class MarigoldV2Normals(MarigoldV2):
    __doc__ = MarigoldV2.__doc__
    gives, task, words = ('normal',), 'normals', 'normals'

    def finish(self, y):
        return {'normal': y}


class MarigoldV2Albedo(MarigoldV2):
    __doc__ = MarigoldV2.__doc__
    gives, task, words = ('albedo',), 'albedo', 'albedo_rgb'      # linear light

    def finish(self, y):
        return {'albedo': np.clip(y / 2 + 0.5, 0, 1)}


class PerFrame:
    """One row of picture words for each frame. The stock video network repeats one row for all frames; the authors' own class does not. This stands in for the tensor and hands the rows over as they are."""

    def __init__(self, rows):
        self.rows, self.shape = rows, (1,) + tuple(rows.shape[1:])

    def repeat_interleave(self, *_, **__):
        return self.rows


class NormalCrafter(Net):
    """NormalCrafter: normals for a whole walk at once, one step, no noise. Built on Stable Video Diffusion.
    Run on a CPU for one walk of 8 frames. The stock network used here gave the same numbers as the authors' own class (compared with small random weights).
    A walk has 8 to 11 frames, the authors' window 14: a walk that fits goes through in one piece, longer clips in overlapping windows."""
    gives, video = ('normal',), True
    WINDOW, STEP, CHUNK = 14, 10, 7                    # the authors' values
    FPS, MOTION, NOISE = 7, 127, 0.0
    EYE = 224                                         # side of the picture for the image encoder

    def __init__(self, vae_dtype=None, **k):
        super().__init__(vae_dtype=vae_dtype or 'fp32', **k)                    # its settings ask for a picture encoder in full precision (force_upcast)
        from diffusers import AutoencoderKLTemporalDecoder, EulerDiscreteScheduler, UNetSpatioTemporalConditionModel
        from transformers import CLIPVisionConfig, CLIPVisionModelWithProjection
        d = 'normalcrafter'; eye = CLIPVisionModelWithProjection(CLIPVisionConfig(**config(WEIGHTS / d / 'image_encoder/config.json')))
        self.assemble(self.build(UNetSpatioTemporalConditionModel, f'{d}/unet/config.json', f'{d}/unet/diffusion_pytorch_model.safetensors'), self.build(AutoencoderKLTemporalDecoder, f'{d}/vae/config.json', f'{d}/vae/diffusion_pytorch_model.safetensors', self.vdt),
                      self.ready(fill(eye, {k: v for k, v in load_file(str(WEIGHTS / d / 'image_encoder/model.fp16.safetensors')).items() if not k.endswith('position_ids')}, 'image encoder'), self.dt),
                      EulerDiscreteScheduler.from_config(config(WEIGHTS / d / 'scheduler/scheduler_config.json')), config(WEIGHTS / d / 'feature_extractor/preprocessor_config.json'))

    def assemble(self, unet, vae, eye, steps, look):
        self.unet, self.vae, self.eye, self.steps = unet, vae, eye, steps
        self.look = [torch.tensor(look[k], device=self.dev, dtype=torch.float32).view(1, 3, 1, 1) for k in ('image_mean', 'image_std')]

    def windows(self, n):
        if n <= self.WINDOW:
            return [(0, n)]
        w = [(i, i + self.WINDOW) for i in range(0, n, self.STEP) if i + self.WINDOW <= n]
        return w if w[-1][1] == n else w + [(n - self.WINDOW, n)]

    @torch.inference_mode()
    def __call__(self, pics, **_):
        from diffusers.pipelines.stable_video_diffusion.pipeline_stable_video_diffusion import _resize_with_antialiasing as shrink
        x = self.tensor(pics, torch.float32); mean, std = self.look; n = len(x)
        words = self.eye(((shrink(x, (self.EYE, self.EYE)) + 1) / 2 - mean).div(std).to(self.dt)).image_embeds.unsqueeze(1)
        parts = lambda q: [q[i:i + self.CHUNK] for i in range(0, n, self.CHUNK)]
        z = torch.cat([self.vae.encode(q.to(self.vdt)).latent_dist.mode() for q in parts(x)]).to(self.dt)[None]
        ids = torch.tensor([[self.FPS, self.MOTION, self.NOISE]], device=self.dev, dtype=self.dt); done = None      # the authors pass 7; stock Stable Video Diffusion would pass 6
        for a, b in self.windows(n):
            y = torch.zeros_like(z[:, a:b]); keep = 0 if done is None else done.shape[1] - a
            if keep: y[:, :keep] = done[:, -keep:]
            self.steps.set_timesteps(1, device=self.dev); t = self.steps.timesteps[0]
            v = self.unet(torch.cat([self.steps.scale_model_input(y, t).to(self.dt), z[:, a:b]], 2), t, encoder_hidden_states=PerFrame(words[a:b]), added_time_ids=ids, return_dict=False)[0]
            y = self.steps.step(v, t, y).prev_sample.to(self.dt)
            if keep:
                w = torch.linspace(1, 0, keep + 2, device=self.dev, dtype=self.dt)[1:-1].view(1, -1, 1, 1, 1); y[:, :keep] = done[:, -keep:] * w + y[:, :keep] * (1 - w)
            done = y if done is None else torch.cat([done[:, :a], y], 1)
        out = torch.cat([self.vae.decode(q.to(self.vdt) / self.vae.config.scaling_factor, num_frames=len(q)).sample.float().cpu() for q in parts(done[0])])
        return {'normal': out.clamp(-1, 1).permute(0, 2, 3, 1).numpy()}


class David(Net):
    """DAViD normals, base size: people only. An ONNX file, so it runs with ONNX Runtime and not with PyTorch.
    With the pinned packages that means on the CPU, on every machine. See setup/ROCM.md for the card."""
    gives, SIDE = ('normal',), 512
    FILE = 'david/normal-model-vitb16_384.onnx'

    def __init__(self, **k):
        super().__init__(**k)
        import onnxruntime as ort
        o = ort.SessionOptions(); o.intra_op_num_threads = torch.get_num_threads()
        self.run = ort.InferenceSession(str(WEIGHTS / self.FILE), o, providers=['CPUExecutionProvider']); self.name = self.run.get_inputs()[0].name

    def __call__(self, pics, **_):
        out = []
        for p in pics:
            h, w = p.shape[:2]; s = max(h, w); q = np.pad(p, ((0, s - h), (0, s - w), (0, 0)), 'edge'); fit = lambda t, n: torch.nn.functional.interpolate(t, (n, n), mode='bicubic', antialias=True, align_corners=False)
            x = torch.from_numpy(q[..., ::-1].copy()).permute(2, 0, 1)[None].float()                                                    # blue, green, red
            y = torch.from_numpy(self.run.run(None, {self.name: (fit(x, self.SIDE) if s != self.SIDE else x).numpy()})[0]).float(); y = y.reshape(1, 3, *y.shape[-2:])
            out.append((fit(y, s) if s != y.shape[-1] else y)[0].permute(1, 2, 0).numpy()[:h, :w])
        return {'normal': np.stack(out)}


NETS = {'lotus': Lotus, 'yoso': Yoso, 'supermat': SuperMat, 'iid': Marigold, 'marigold-normals': MarigoldNormals, 'delight': Delight,
        'marigold-v2-normals': MarigoldV2Normals, 'marigold-v2-albedo': MarigoldV2Albedo, 'normalcrafter': NormalCrafter, 'david': David}


def load(name, device='auto', dtype='bf16', vae_dtype=None, attention='auto', **k):
    """attention=plain switches off the fast ways to compute attention, for a card on which setup/check.py finds them wrong or slow. It takes more memory."""
    if attention not in ('auto', 'plain'): raise SystemExit('attention: auto or plain')
    if attention == 'plain': torch.backends.cuda.enable_flash_sdp(False); torch.backends.cuda.enable_mem_efficient_sdp(False)
    known = json.loads((KIT / 'models/manifest.json').read_text(encoding='utf-8'))['models']; missing = [n for n in known[name].get('needs', []) + [name] if not (WEIGHTS / known[n].get('folder', n)).is_dir()]
    if missing: raise SystemExit(f'No weights of {", ".join(missing)} in {WEIGHTS}. Get them with models/fetch.py {name}, or name another folder in KIT_WEIGHTS.')
    from diffusers.utils import logging
    logging.set_verbosity_error()                    # it warns about layers to be kept in fp32 and then lists none
    return NETS[name](device=pick_device(device), dtype=dtype, vae_dtype=vae_dtype, **k)
