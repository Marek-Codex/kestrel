//! Exact 1-Euro adaptive low-pass filter for jitter-free yet snappy motion tracking.

use std::f32::consts::PI;

#[inline]
fn alpha(cutoff: f32, dt: f32) -> f32 {
    let c = cutoff.max(1e-4);
    let r = 2.0 * PI * c * dt;
    r / (r + 1.0)
}

#[derive(Debug, Clone, Copy)]
pub struct OneEuroScalar {
    min_cutoff: f32,
    beta: f32,
    d_cutoff: f32,
    x_prev: Option<f32>,
    dx_prev: f32,
}

impl OneEuroScalar {
    pub fn new(min_cutoff: f32, beta: f32, d_cutoff: f32) -> Self {
        Self {
            min_cutoff,
            beta,
            d_cutoff,
            x_prev: None,
            dx_prev: 0.0,
        }
    }

    pub fn set_params(&mut self, min_cutoff: f32, beta: f32, d_cutoff: f32) {
        self.min_cutoff = min_cutoff.max(0.05);
        self.beta = beta.max(0.0);
        self.d_cutoff = d_cutoff.max(0.05);
    }

    pub fn reset(&mut self) {
        self.x_prev = None;
        self.dx_prev = 0.0;
    }

    pub fn filter(&mut self, x: f32, dt_sec: f32) -> f32 {
        let dt = dt_sec.clamp(1.0 / 500.0, 0.25);
        if !x.is_finite() {
            return self.x_prev.unwrap_or(0.0);
        }
        let Some(prev) = self.x_prev else {
            self.x_prev = Some(x);
            self.dx_prev = 0.0;
            return x;
        };
        let dx = (x - prev) / dt;
        let a_d = alpha(self.d_cutoff, dt);
        let dx_hat = self.dx_prev + a_d * (dx - self.dx_prev);
        let cutoff = self.min_cutoff + self.beta * dx_hat.abs();
        let a = alpha(cutoff, dt);
        let x_hat = prev + a * (x - prev);
        self.x_prev = Some(x_hat);
        self.dx_prev = dx_hat;
        x_hat
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OneEuroVec3 {
    axes: [OneEuroScalar; 3],
}

impl OneEuroVec3 {
    pub fn new(min_cutoff: f32, beta: f32, d_cutoff: f32) -> Self {
        Self {
            axes: [OneEuroScalar::new(min_cutoff, beta, d_cutoff); 3],
        }
    }

    pub fn set_params(&mut self, min_cutoff: f32, beta: f32, d_cutoff: f32) {
        for a in &mut self.axes {
            a.set_params(min_cutoff, beta, d_cutoff);
        }
    }

    pub fn reset(&mut self) {
        for a in &mut self.axes {
            a.reset();
        }
    }

    pub fn filter(&mut self, v: [f32; 3], dt_sec: f32) -> [f32; 3] {
        [
            self.axes[0].filter(v[0], dt_sec),
            self.axes[1].filter(v[1], dt_sec),
            self.axes[2].filter(v[2], dt_sec),
        ]
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OneEuroQuat {
    axes: [OneEuroScalar; 4],
    prev_q: Option<[f32; 4]>,
}

impl OneEuroQuat {
    pub fn new(min_cutoff: f32, beta: f32, d_cutoff: f32) -> Self {
        Self {
            axes: [OneEuroScalar::new(min_cutoff, beta, d_cutoff); 4],
            prev_q: None,
        }
    }

    pub fn set_params(&mut self, min_cutoff: f32, beta: f32, d_cutoff: f32) {
        for a in &mut self.axes {
            a.set_params(min_cutoff, beta, d_cutoff);
        }
    }

    pub fn reset(&mut self) {
        for a in &mut self.axes {
            a.reset();
        }
        self.prev_q = None;
    }

    pub fn filter(&mut self, q_in: [f32; 4], dt_sec: f32) -> [f32; 4] {
        let mut q = q_in;
        if let Some(prev) = self.prev_q {
            // Shortest-arc hemisphere alignment prevents 360-degree sign flips.
            let dot = prev[0] * q[0] + prev[1] * q[1] + prev[2] * q[2] + prev[3] * q[3];
            if dot < 0.0 {
                q = [-q[0], -q[1], -q[2], -q[3]];
            }
        }
        let f = [
            self.axes[0].filter(q[0], dt_sec),
            self.axes[1].filter(q[1], dt_sec),
            self.axes[2].filter(q[2], dt_sec),
            self.axes[3].filter(q[3], dt_sec),
        ];
        let len = (f[0] * f[0] + f[1] * f[1] + f[2] * f[2] + f[3] * f[3])
            .sqrt()
            .max(1e-6);
        let norm = [f[0] / len, f[1] / len, f[2] / len, f[3] / len];
        self.prev_q = Some(norm);
        norm
    }
}
