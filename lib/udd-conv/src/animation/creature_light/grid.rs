//! Gaussian blurs and the smoothing solver of the creature light, on grids of `f32` values. Every sum is taken in one
//! fixed order, so a result depends on the input alone.

/// A Gaussian ends this many standard deviations from its centre.
const KERNEL_REACH: f32 = 4.0;
/// Sums that the compiler keeps side by side in one vector register.
const LANES: usize = 8;
/// Values added up in `f32` before the sum goes on in `f64`.
const SUM_BLOCK: usize = 1024;
/// Keeps divisions by a vanishing sum finite.
const TINY: f64 = 1e-30;
/// Added to the diagonal of the smoothing system, so that a texel tied to nothing can be solved.
const DIAGONAL_FLOOR: f32 = 1e-12;

/// The weights of a Gaussian from its centre outwards; over both sides they add up to 1.
fn half_kernel(sigma: f32) -> Vec<f32> {
    let radius = (KERNEL_REACH * sigma).round() as usize;
    let weights: Vec<f64> =
        (0..=radius).map(|distance| (-0.5 * (distance as f64 / f64::from(sigma)).powi(2)).exp()).collect();
    let total = weights[0] + 2.0 * weights[1..].iter().sum::<f64>();
    weights.iter().map(|weight| (weight / total) as f32).collect()
}

fn add_scaled(out: &mut [f32], values: &[f32], scale: f32) {
    for (out, value) in out.iter_mut().zip(values) {
        *out += scale * value;
    }
}

/// Gaussian blur of a grid of `N` values per texel, in rows of `width`. What lies outside the grid counts as zero.
pub(super) fn blur<const N: usize>(grid: &[[f32; N]], width: usize, sigma: f32) -> Vec<[f32; N]> {
    blur_columns(&blur_rows(grid, width, sigma), width, sigma)
}

/// The part of [`blur`] along the rows.
pub(super) fn blur_rows<const N: usize>(grid: &[[f32; N]], width: usize, sigma: f32) -> Vec<[f32; N]> {
    let kernel = half_kernel(sigma);
    let mut blurred = vec![[0.0; N]; grid.len()];
    for (out, row) in blurred.chunks_exact_mut(width).zip(grid.chunks_exact(width)) {
        add_scaled(out.as_flattened_mut(), row.as_flattened(), kernel[0]);
        for (distance, &weight) in kernel.iter().enumerate().take(width).skip(1) {
            add_scaled(out[..width - distance].as_flattened_mut(), row[distance..].as_flattened(), weight);
            add_scaled(out[distance..].as_flattened_mut(), row[..width - distance].as_flattened(), weight);
        }
    }
    blurred
}

fn blur_columns<const N: usize>(grid: &[[f32; N]], width: usize, sigma: f32) -> Vec<[f32; N]> {
    let kernel = half_kernel(sigma);
    let mut blurred = vec![[0.0; N]; grid.len()];
    for (y, out) in blurred.chunks_exact_mut(width).enumerate() {
        add_rows(out, grid, width, y, &kernel);
    }
    blurred
}

/// Adds the rows of `grid` around row `y` to `out`, weighted by the kernel.
fn add_rows<const N: usize>(out: &mut [[f32; N]], grid: &[[f32; N]], width: usize, y: usize, kernel: &[f32]) {
    let height = grid.len() / width;
    let radius = kernel.len() - 1;
    for near in y.saturating_sub(radius)..(y + radius + 1).min(height) {
        let row = &grid[near * width..(near + 1) * width];
        add_scaled(out.as_flattened_mut(), row.as_flattened(), kernel[near.abs_diff(y)]);
    }
}

/// [`blur`], worked out only for the texel in the middle of every `step` x `step` square: the grid made `step` times
/// smaller. The sides of the grid are multiples of `step`.
pub(super) fn blur_and_shrink<const N: usize>(
    grid: &[[f32; N]],
    width: usize,
    step: usize,
    sigma: f32,
) -> Vec<[f32; N]> {
    let kernel = half_kernel(sigma);
    let radius = kernel.len() - 1;
    let small_width = width / step;
    let mut small = vec![[0.0; N]; grid.len() / (step * step)];
    let mut line = vec![[0.0; N]; width];
    for (small_y, out) in small.chunks_exact_mut(small_width).enumerate() {
        line.fill([0.0; N]);
        add_rows(&mut line, grid, width, small_y * step + step / 2, &kernel);
        for (small_x, out) in out.iter_mut().enumerate() {
            let x = small_x * step + step / 2;
            for near in x.saturating_sub(radius)..(x + radius + 1).min(width) {
                add_scaled(out, &line[near], kernel[near.abs_diff(x)]);
            }
        }
    }
    small
}

/// The texels at most `margin` columns and rows away from a marked one.
pub(super) fn widened(marked: &[bool], width: usize, margin: usize) -> Vec<bool> {
    let height = marked.len() / width;
    let mut along_rows = vec![false; marked.len()];
    for y in 0..height {
        widen_line(marked, &mut along_rows, y * width, 1, width, margin);
    }
    let mut widened = vec![false; marked.len()];
    for x in 0..width {
        widen_line(&along_rows, &mut widened, x, width, height, margin);
    }
    widened
}

/// [`widened`] along one line of `length` texels, `stride` apart from `start` on.
fn widen_line(marked: &[bool], out: &mut [bool], start: usize, stride: usize, length: usize, margin: usize) {
    let mut reached = 0;
    for i in (0..length).filter(|i| marked[start + i * stride]) {
        let end = (i + margin + 1).min(length);
        for near in i.saturating_sub(margin).max(reached)..end {
            out[start + near * stride] = true;
        }
        reached = end;
    }
}

/// How strongly each texel is tied to the one on its right and to the one below it: 0 to 1.
pub(super) struct Ties {
    pub right: Vec<f32>,
    pub down: Vec<f32>,
}

/// The sum of the products, in `f32` within a block and in `f64` over the blocks.
fn dot(a: &[f32], b: &[f32]) -> f64 {
    let mut total = 0.0;
    for (a, b) in a.chunks(SUM_BLOCK).zip(b.chunks(SUM_BLOCK)) {
        let (a_lanes, a_rest) = a.as_chunks::<LANES>();
        let (b_lanes, b_rest) = b.as_chunks::<LANES>();
        let mut sums = [0f32; LANES];
        for (a, b) in a_lanes.iter().zip(b_lanes) {
            for lane in 0..LANES {
                sums[lane] += a[lane] * b[lane];
            }
        }
        let rest: f32 = a_rest.iter().zip(b_rest).map(|(a, b)| a * b).sum();
        total += f64::from(sums.iter().sum::<f32>() + rest);
    }
    total
}

/// A surface that stays near `target`, as strongly as `hold` says, and is level where texels are tied. It is the
/// solution of `(hold + ties) surface = hold * target`, approached from `target` in `steps` steps of conjugate
/// gradient; fewer steps level it over shorter distances.
pub(super) fn smooth(target: &[f32], hold: &[f32], ties: &Ties, width: usize, steps: usize) -> Vec<f32> {
    let system = SmoothingSystem::new(hold, ties, width);
    let mut surface = target.to_vec();
    let mut product = vec![0.0; target.len()];
    system.multiply(&system.padded(target), &mut product);
    let mut residual: Vec<f32> =
        product.iter().zip(target).zip(hold).map(|((product, target), hold)| hold * target - product).collect();
    let mut scaled: Vec<f32> = residual.iter().zip(&system.inverse).map(|(r, inverse)| r * inverse).collect();
    let mut direction = system.padded(&scaled);
    let inside = system.pad..system.pad + target.len();
    let mut error = dot(&residual, &scaled);
    for _ in 0..steps {
        system.multiply(&direction, &mut product);
        let direction = &mut direction[inside.clone()];
        let length = (error / dot(direction, &product).max(TINY)) as f32;
        add_scaled(&mut surface, direction, length);
        add_scaled(&mut residual, &product, -length);
        for ((scaled, r), inverse) in scaled.iter_mut().zip(&residual).zip(&system.inverse) {
            *scaled = r * inverse;
        }
        let new_error = dot(&residual, &scaled);
        let keep = (new_error / error.max(TINY)) as f32;
        for (direction, scaled) in direction.iter_mut().zip(&scaled) {
            *direction = scaled + keep * *direction;
        }
        error = new_error;
    }
    surface
}

/// The matrix of [`smooth`]. Its grids have a row and a texel of zeros before the first texel and after the last, so
/// that every texel has four neighbours.
struct SmoothingSystem {
    width: usize,
    pad: usize,
    right: Vec<f32>,
    down: Vec<f32>,
    diagonal: Vec<f32>,
    /// One over the diagonal: the preconditioner.
    inverse: Vec<f32>,
}

impl SmoothingSystem {
    fn new(hold: &[f32], ties: &Ties, width: usize) -> Self {
        let pad = width + 1;
        let right = pad_both_ends(&ties.right, pad);
        let down = pad_both_ends(&ties.down, pad);
        let diagonal: Vec<f32> = hold
            .iter()
            .zip(pad..)
            .map(|(hold, i)| hold + DIAGONAL_FLOOR + right[i] + right[i - 1] + down[i] + down[i - width])
            .collect();
        let inverse = diagonal.iter().map(|value| 1.0 / value).collect();
        Self { width, pad, right, down, diagonal, inverse }
    }

    fn padded(&self, values: &[f32]) -> Vec<f32> {
        pad_both_ends(values, self.pad)
    }

    /// The matrix times `x`, a padded grid.
    fn multiply(&self, x: &[f32], out: &mut [f32]) {
        let count = out.len();
        // Equally long slices: the compiler then needs no bounds checks in the loop.
        let own = &x[self.pad..][..count];
        let (on_right, on_left) = (&x[self.pad + 1..][..count], &x[self.pad - 1..][..count]);
        let (below, above) = (&x[self.pad + self.width..][..count], &x[self.pad - self.width..][..count]);
        let (to_right, to_left) = (&self.right[self.pad..][..count], &self.right[self.pad - 1..][..count]);
        let (to_below, to_above) = (&self.down[self.pad..][..count], &self.down[self.pad - self.width..][..count]);
        let diagonal = &self.diagonal[..count];
        for i in 0..count {
            out[i] = diagonal[i] * own[i]
                - to_right[i] * on_right[i]
                - to_left[i] * on_left[i]
                - to_below[i] * below[i]
                - to_above[i] * above[i];
        }
    }
}

fn pad_both_ends(values: &[f32], pad: usize) -> Vec<f32> {
    let mut padded = vec![0.0; values.len() + 2 * pad];
    padded[pad..pad + values.len()].copy_from_slice(values);
    padded
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 24;
    const HEIGHT: usize = 16;
    const SIGMA: f32 = 1.5;

    /// A grid of two planes without any pattern to it.
    fn grid() -> Vec<[f32; 2]> {
        (0..WIDTH * HEIGHT).map(|i| [(i * i % 17) as f32, (i * 7 % 11) as f32]).collect()
    }

    #[test]
    fn a_blur_spreads_one_texel_as_a_gaussian() {
        let mut grid = vec![[0f32]; WIDTH * HEIGHT];
        let centre = HEIGHT / 2 * WIDTH + WIDTH / 2;
        grid[centre] = [1.0];
        let blurred = blur(&grid, WIDTH, SIGMA);
        let sum: f32 = blurred.iter().map(|[value]| value).sum();
        assert!((sum - 1.0).abs() < 1e-5, "{sum}");
        let fall = (-0.5 / (SIGMA * SIGMA)).exp();
        for neighbour in [centre + 1, centre - 1, centre + WIDTH, centre - WIDTH] {
            assert!((blurred[neighbour][0] / blurred[centre][0] - fall).abs() < 1e-5);
        }
    }

    #[test]
    fn a_shrunk_blur_is_the_blur_read_at_the_middles() {
        const STEP: usize = 4;
        let blurred = blur(&grid(), WIDTH, SIGMA);
        let shrunk = blur_and_shrink(&grid(), WIDTH, STEP, SIGMA);
        assert_eq!(shrunk.len(), WIDTH / STEP * (HEIGHT / STEP));
        for (i, small) in shrunk.iter().enumerate() {
            let (x, y) = (i % (WIDTH / STEP) * STEP + STEP / 2, i / (WIDTH / STEP) * STEP + STEP / 2);
            for (small, value) in small.iter().zip(&blurred[y * WIDTH + x]) {
                assert!((small - value).abs() < 1e-4, "{small} and {value}");
            }
        }
    }

    #[test]
    fn widening_marks_a_square() {
        const MARGIN: usize = 3;
        let marks = [(2, 1), (5, 2), (WIDTH - 1, HEIGHT - 1)];
        let marked: Vec<bool> = (0..WIDTH * HEIGHT).map(|i| marks.contains(&(i % WIDTH, i / WIDTH))).collect();
        for (i, widened) in widened(&marked, WIDTH, MARGIN).into_iter().enumerate() {
            let (x, y) = (i % WIDTH, i / WIDTH);
            let near = marks.iter().any(|mark| x.abs_diff(mark.0) <= MARGIN && y.abs_diff(mark.1) <= MARGIN);
            assert_eq!(widened, near, "{i}");
        }
    }

    #[test]
    fn smoothing_levels_what_is_tied_and_keeps_steps_that_are_not() {
        const LEFT: f32 = 1.0;
        const RIGHT: f32 = 5.0;
        const STEPS: usize = 100;
        let left = |i: usize| i % WIDTH < WIDTH / 2;
        // Each half alternates around its own level.
        let target: Vec<f32> = (0..WIDTH * HEIGHT)
            .map(|i| (if left(i) { LEFT } else { RIGHT }) + if (i % WIDTH + i / WIDTH) % 2 == 0 { 0.5 } else { -0.5 })
            .collect();
        let ties = Ties {
            right: (0..WIDTH * HEIGHT)
                .map(|i| if (i + 1) % WIDTH == 0 || i % WIDTH + 1 == WIDTH / 2 { 0.0 } else { 1.0 })
                .collect(),
            down: (0..WIDTH * HEIGHT).map(|i| if i / WIDTH + 1 == HEIGHT { 0.0 } else { 1.0 }).collect(),
        };
        let surface = smooth(&target, &vec![0.01; WIDTH * HEIGHT], &ties, WIDTH, STEPS);
        for (i, value) in surface.iter().enumerate() {
            let level = if left(i) { LEFT } else { RIGHT };
            assert!((value - level).abs() < 0.01, "{i}: {value}");
        }
    }
}
