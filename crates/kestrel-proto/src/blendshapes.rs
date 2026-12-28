//! Standard blendshape tables: 52 ARKit, 68 OpenXR (XR_ANDROID_face_tracking), and 11 VRM presets.

pub const ARKIT_COUNT: usize = 52;
pub const OPENXR_COUNT: usize = 68;
pub const VRM_COUNT: usize = 11;

/// Exact 52 Apple ARKit / iFacialMocap / VTube Studio / Warudo camelCase blendshape names.
pub const ARKIT_NAMES: [&str; ARKIT_COUNT] = [
    "eyeBlinkLeft",
    "eyeLookDownLeft",
    "eyeLookInLeft",
    "eyeLookOutLeft",
    "eyeLookUpLeft",
    "eyeSquintLeft",
    "eyeWideLeft",
    "eyeBlinkRight",
    "eyeLookDownRight",
    "eyeLookInRight",
    "eyeLookOutRight",
    "eyeLookUpRight",
    "eyeSquintRight",
    "eyeWideRight",
    "jawForward",
    "jawLeft",
    "jawRight",
    "jawOpen",
    "mouthClose",
    "mouthFunnel",
    "mouthPucker",
    "mouthLeft",
    "mouthRight",
    "mouthSmileLeft",
    "mouthSmileRight",
    "mouthFrownLeft",
    "mouthFrownRight",
    "mouthDimpleLeft",
    "mouthDimpleRight",
    "mouthStretchLeft",
    "mouthStretchRight",
    "mouthRollLower",
    "mouthRollUpper",
    "mouthShrugLower",
    "mouthShrugUpper",
    "mouthPressLeft",
    "mouthPressRight",
    "mouthLowerDownLeft",
    "mouthLowerDownRight",
    "mouthUpperUpLeft",
    "mouthUpperUpRight",
    "browDownLeft",
    "browDownRight",
    "browInnerUp",
    "browOuterUpLeft",
    "browOuterUpRight",
    "cheekPuff",
    "cheekSquintLeft",
    "cheekSquintRight",
    "noseSneerLeft",
    "noseSneerRight",
    "tongueOut",
];

#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArKitBlendshape {
    EyeBlinkLeft = 0,
    EyeLookDownLeft = 1,
    EyeLookInLeft = 2,
    EyeLookOutLeft = 3,
    EyeLookUpLeft = 4,
    EyeSquintLeft = 5,
    EyeWideLeft = 6,
    EyeBlinkRight = 7,
    EyeLookDownRight = 8,
    EyeLookInRight = 9,
    EyeLookOutRight = 10,
    EyeLookUpRight = 11,
    EyeSquintRight = 12,
    EyeWideRight = 13,
    JawForward = 14,
    JawLeft = 15,
    JawRight = 16,
    JawOpen = 17,
    MouthClose = 18,
    MouthFunnel = 19,
    MouthPucker = 20,
    MouthLeft = 21,
    MouthRight = 22,
    MouthSmileLeft = 23,
    MouthSmileRight = 24,
    MouthFrownLeft = 25,
    MouthFrownRight = 26,
    MouthDimpleLeft = 27,
    MouthDimpleRight = 28,
    MouthStretchLeft = 29,
    MouthStretchRight = 30,
    MouthRollLower = 31,
    MouthRollUpper = 32,
    MouthShrugLower = 33,
    MouthShrugUpper = 34,
    MouthPressLeft = 35,
    MouthPressRight = 36,
    MouthLowerDownLeft = 37,
    MouthLowerDownRight = 38,
    MouthUpperUpLeft = 39,
    MouthUpperUpRight = 40,
    BrowDownLeft = 41,
    BrowDownRight = 42,
    BrowInnerUp = 43,
    BrowOuterUpLeft = 44,
    BrowOuterUpRight = 45,
    CheekPuff = 46,
    CheekSquintLeft = 47,
    CheekSquintRight = 48,
    NoseSneerLeft = 49,
    NoseSneerRight = 50,
    TongueOut = 51,
}

impl ArKitBlendshape {
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    #[inline]
    pub const fn name(self) -> &'static str {
        ARKIT_NAMES[self as usize]
    }
}

/// Exact 68 OpenXR (`XR_ANDROID_face_tracking`) blendshape names (63 face + 5 tongue).
pub const OPENXR_NAMES: [&str; OPENXR_COUNT] = [
    "browLowererL",
    "browLowererR",
    "cheekPuffL",
    "cheekPuffR",
    "cheekRaiserL",
    "cheekRaiserR",
    "cheekSuckL",
    "cheekSuckR",
    "chinRaiserB",
    "chinRaiserT",
    "dimplerL",
    "dimplerR",
    "eyesClosedL",
    "eyesClosedR",
    "eyesLookDownL",
    "eyesLookDownR",
    "eyesLookLeftL",
    "eyesLookLeftR",
    "eyesLookRightL",
    "eyesLookRightR",
    "eyesLookUpL",
    "eyesLookUpR",
    "innerBrowRaiserL",
    "innerBrowRaiserR",
    "jawDrop",
    "jawSidewaysLeft",
    "jawSidewaysRight",
    "jawThrust",
    "lidTightenerL",
    "lidTightenerR",
    "lipCornerDepressorL",
    "lipCornerDepressorR",
    "lipCornerPullerL",
    "lipCornerPullerR",
    "lipFunnelerLB",
    "lipFunnelerLT",
    "lipFunnelerRB",
    "lipFunnelerRT",
    "lipPressorL",
    "lipPressorR",
    "lipPuckerL",
    "lipPuckerR",
    "lipStretcherL",
    "lipStretcherR",
    "lipSuckLB",
    "lipSuckLT",
    "lipSuckRB",
    "lipSuckRT",
    "lipTightenerL",
    "lipTightenerR",
    "lipsToward",
    "lowerLipDepressorL",
    "lowerLipDepressorR",
    "mouthLeft",
    "mouthRight",
    "noseWrinklerL",
    "noseWrinklerR",
    "outerBrowRaiserL",
    "outerBrowRaiserR",
    "upperLidRaiserL",
    "upperLidRaiserR",
    "upperLipRaiserL",
    "upperLipRaiserR",
    "tongueOut",
    "tongueLeft",
    "tongueRight",
    "tongueUp",
    "tongueDown",
];

/// Exact 11 standard VRM 0.x/1.0 expression names.
pub const VRM_NAMES: [&str; VRM_COUNT] = [
    "A", "I", "U", "E", "O", "Blink_L", "Blink_R", "Joy", "Angry", "Sorrow", "Fun",
];

#[repr(usize)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VrmExpression {
    A = 0,
    I = 1,
    U = 2,
    E = 3,
    O = 4,
    BlinkL = 5,
    BlinkR = 6,
    Joy = 7,
    Angry = 8,
    Sorrow = 9,
    Fun = 10,
}

#[inline]
fn c01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Deterministic mapping from 68 OpenXR (`XR_ANDROID_face_tracking`) blendshapes to 52 ARKit.
pub fn map_openxr_to_arkit(ox: &[f32; OPENXR_COUNT]) -> [f32; ARKIT_COUNT] {
    use ArKitBlendshape as A;
    let mut out = [0.0f32; ARKIT_COUNT];
    let avg2 = |i: usize, j: usize| c01(0.5 * (ox[i] + ox[j]));
    let avg4 = |a: usize, b: usize, c: usize, d: usize| c01(0.25 * (ox[a] + ox[b] + ox[c] + ox[d]));

    // Eyes (left: 12 closed, 14 down, 16 left/out, 18 right/in, 20 up, 28 tightener, 59 upperLidRaiser)
    out[A::EyeBlinkLeft.index()] = c01(ox[12]);
    out[A::EyeLookDownLeft.index()] = c01(ox[14]);
    out[A::EyeLookOutLeft.index()] = c01(ox[16]);
    out[A::EyeLookInLeft.index()] = c01(ox[18]);
    out[A::EyeLookUpLeft.index()] = c01(ox[20]);
    out[A::EyeSquintLeft.index()] = c01(ox[28]);
    out[A::EyeWideLeft.index()] = c01(ox[59]);

    // Eyes (right: 13 closed, 15 down, 17 left/in, 19 right/out, 21 up, 29 tightener, 60 upperLidRaiser)
    out[A::EyeBlinkRight.index()] = c01(ox[13]);
    out[A::EyeLookDownRight.index()] = c01(ox[15]);
    out[A::EyeLookInRight.index()] = c01(ox[17]);
    out[A::EyeLookOutRight.index()] = c01(ox[19]);
    out[A::EyeLookUpRight.index()] = c01(ox[21]);
    out[A::EyeSquintRight.index()] = c01(ox[29]);
    out[A::EyeWideRight.index()] = c01(ox[60]);

    // Jaw
    out[A::JawForward.index()] = c01(ox[27]);
    out[A::JawLeft.index()] = c01(ox[25]);
    out[A::JawRight.index()] = c01(ox[26]);
    out[A::JawOpen.index()] = c01(ox[24]);

    // Mouth
    out[A::MouthClose.index()] = c01(ox[50]);
    out[A::MouthFunnel.index()] = avg4(34, 35, 36, 37);
    out[A::MouthPucker.index()] = avg2(40, 41);
    out[A::MouthLeft.index()] = c01(ox[53]);
    out[A::MouthRight.index()] = c01(ox[54]);
    out[A::MouthSmileLeft.index()] = c01(ox[32]);
    out[A::MouthSmileRight.index()] = c01(ox[33]);
    out[A::MouthFrownLeft.index()] = c01(ox[30]);
    out[A::MouthFrownRight.index()] = c01(ox[31]);
    out[A::MouthDimpleLeft.index()] = c01(ox[10]);
    out[A::MouthDimpleRight.index()] = c01(ox[11]);
    out[A::MouthStretchLeft.index()] = c01(ox[42]);
    out[A::MouthStretchRight.index()] = c01(ox[43]);
    out[A::MouthRollLower.index()] = avg2(44, 46);
    out[A::MouthRollUpper.index()] = avg2(45, 47);
    out[A::MouthShrugLower.index()] = c01(ox[8]);
    out[A::MouthShrugUpper.index()] = c01(ox[9]);
    out[A::MouthPressLeft.index()] = c01(ox[38]);
    out[A::MouthPressRight.index()] = c01(ox[39]);
    out[A::MouthLowerDownLeft.index()] = c01(ox[51]);
    out[A::MouthLowerDownRight.index()] = c01(ox[52]);
    out[A::MouthUpperUpLeft.index()] = c01(ox[61]);
    out[A::MouthUpperUpRight.index()] = c01(ox[62]);

    // Brows
    out[A::BrowDownLeft.index()] = c01(ox[0]);
    out[A::BrowDownRight.index()] = c01(ox[1]);
    out[A::BrowInnerUp.index()] = avg2(22, 23);
    out[A::BrowOuterUpLeft.index()] = c01(ox[57]);
    out[A::BrowOuterUpRight.index()] = c01(ox[58]);

    // Cheeks, Nose, Tongue
    out[A::CheekPuff.index()] = avg2(2, 3);
    out[A::CheekSquintLeft.index()] = c01(ox[4]);
    out[A::CheekSquintRight.index()] = c01(ox[5]);
    out[A::NoseSneerLeft.index()] = c01(ox[55]);
    out[A::NoseSneerRight.index()] = c01(ox[56]);
    out[A::TongueOut.index()] = c01(ox[63]);
    out
}

/// Maps 52 ARKit blendshapes into a best-effort 68-channel OpenXR vector (tongue directions 0).
pub fn map_arkit_to_openxr(arkit: &[f32; ARKIT_COUNT]) -> [f32; OPENXR_COUNT] {
    use ArKitBlendshape as A;
    let mut ox = [0.0f32; OPENXR_COUNT];
    ox[0] = c01(arkit[A::BrowDownLeft.index()]);
    ox[1] = c01(arkit[A::BrowDownRight.index()]);
    let puff = c01(arkit[A::CheekPuff.index()]);
    ox[2] = puff;
    ox[3] = puff;
    ox[4] = c01(arkit[A::CheekSquintLeft.index()]);
    ox[5] = c01(arkit[A::CheekSquintRight.index()]);
    ox[8] = c01(arkit[A::MouthShrugLower.index()]);
    ox[9] = c01(arkit[A::MouthShrugUpper.index()]);
    ox[10] = c01(arkit[A::MouthDimpleLeft.index()]);
    ox[11] = c01(arkit[A::MouthDimpleRight.index()]);
    ox[12] = c01(arkit[A::EyeBlinkLeft.index()]);
    ox[13] = c01(arkit[A::EyeBlinkRight.index()]);
    ox[14] = c01(arkit[A::EyeLookDownLeft.index()]);
    ox[15] = c01(arkit[A::EyeLookDownRight.index()]);
    ox[16] = c01(arkit[A::EyeLookOutLeft.index()]);
    ox[17] = c01(arkit[A::EyeLookInRight.index()]);
    ox[18] = c01(arkit[A::EyeLookInLeft.index()]);
    ox[19] = c01(arkit[A::EyeLookOutRight.index()]);
    ox[20] = c01(arkit[A::EyeLookUpLeft.index()]);
    ox[21] = c01(arkit[A::EyeLookUpRight.index()]);
    let inner = c01(arkit[A::BrowInnerUp.index()]);
    ox[22] = inner;
    ox[23] = inner;
    ox[24] = c01(arkit[A::JawOpen.index()]);
    ox[25] = c01(arkit[A::JawLeft.index()]);
    ox[26] = c01(arkit[A::JawRight.index()]);
    ox[27] = c01(arkit[A::JawForward.index()]);
    ox[28] = c01(arkit[A::EyeSquintLeft.index()]);
    ox[29] = c01(arkit[A::EyeSquintRight.index()]);
    ox[30] = c01(arkit[A::MouthFrownLeft.index()]);
    ox[31] = c01(arkit[A::MouthFrownRight.index()]);
    ox[32] = c01(arkit[A::MouthSmileLeft.index()]);
    ox[33] = c01(arkit[A::MouthSmileRight.index()]);
    let funnel = c01(arkit[A::MouthFunnel.index()]);
    ox[34] = funnel;
    ox[35] = funnel;
    ox[36] = funnel;
    ox[37] = funnel;
    ox[38] = c01(arkit[A::MouthPressLeft.index()]);
    ox[39] = c01(arkit[A::MouthPressRight.index()]);
    let pucker = c01(arkit[A::MouthPucker.index()]);
    ox[40] = pucker;
    ox[41] = pucker;
    ox[42] = c01(arkit[A::MouthStretchLeft.index()]);
    ox[43] = c01(arkit[A::MouthStretchRight.index()]);
    let rlow = c01(arkit[A::MouthRollLower.index()]);
    let rup = c01(arkit[A::MouthRollUpper.index()]);
    ox[44] = rlow;
    ox[45] = rup;
    ox[46] = rlow;
    ox[47] = rup;
    ox[50] = c01(arkit[A::MouthClose.index()]);
    ox[51] = c01(arkit[A::MouthLowerDownLeft.index()]);
    ox[52] = c01(arkit[A::MouthLowerDownRight.index()]);
    ox[53] = c01(arkit[A::MouthLeft.index()]);
    ox[54] = c01(arkit[A::MouthRight.index()]);
    ox[55] = c01(arkit[A::NoseSneerLeft.index()]);
    ox[56] = c01(arkit[A::NoseSneerRight.index()]);
    ox[57] = c01(arkit[A::BrowOuterUpLeft.index()]);
    ox[58] = c01(arkit[A::BrowOuterUpRight.index()]);
    ox[59] = c01(arkit[A::EyeWideLeft.index()]);
    ox[60] = c01(arkit[A::EyeWideRight.index()]);
    ox[61] = c01(arkit[A::MouthUpperUpLeft.index()]);
    ox[62] = c01(arkit[A::MouthUpperUpRight.index()]);
    ox[63] = c01(arkit[A::TongueOut.index()]);
    ox
}

/// Canonical Left/Right symmetric Apple ARKit blendshape pairs.
pub const ARKIT_LR_PAIRS: [(ArKitBlendshape, ArKitBlendshape); 20] = {
    use ArKitBlendshape as A;
    [
        (A::EyeBlinkLeft, A::EyeBlinkRight),
        (A::EyeLookDownLeft, A::EyeLookDownRight),
        (A::EyeLookInLeft, A::EyeLookInRight),
        (A::EyeLookOutLeft, A::EyeLookOutRight),
        (A::EyeLookUpLeft, A::EyeLookUpRight),
        (A::EyeSquintLeft, A::EyeSquintRight),
        (A::EyeWideLeft, A::EyeWideRight),
        (A::JawLeft, A::JawRight),
        (A::MouthLeft, A::MouthRight),
        (A::MouthSmileLeft, A::MouthSmileRight),
        (A::MouthFrownLeft, A::MouthFrownRight),
        (A::MouthDimpleLeft, A::MouthDimpleRight),
        (A::MouthStretchLeft, A::MouthStretchRight),
        (A::MouthPressLeft, A::MouthPressRight),
        (A::MouthLowerDownLeft, A::MouthLowerDownRight),
        (A::MouthUpperUpLeft, A::MouthUpperUpRight),
        (A::BrowDownLeft, A::BrowDownRight),
        (A::BrowOuterUpLeft, A::BrowOuterUpRight),
        (A::CheekSquintLeft, A::CheekSquintRight),
        (A::NoseSneerLeft, A::NoseSneerRight),
    ]
};

/// Returns the mirrored opposite-side ARKit blendshape if `bs` is lateralized, or `bs` unchanged.
#[inline]
pub fn swap_arkit_lr(bs: ArKitBlendshape) -> ArKitBlendshape {
    for &(l, r) in &ARKIT_LR_PAIRS {
        if bs == l {
            return r;
        }
        if bs == r {
            return l;
        }
    }
    bs
}

/// Canonical Left/Right symmetric OpenXR (`XR_ANDROID_face_tracking`) blendshape pairs.
pub const OPENXR_LR_PAIRS: [(usize, usize); 30] = [
    (0, 1),   // browLowererL/R
    (2, 3),   // cheekPuffL/R
    (4, 5),   // cheekRaiserL/R
    (6, 7),   // cheekSuckL/R
    (10, 11), // dimplerL/R
    (12, 13), // eyesClosedL/R
    (14, 15), // eyesLookDownL/R
    (16, 19), // eyesLookLeftL <-> eyesLookRightR
    (17, 18), // eyesLookLeftR <-> eyesLookRightL
    (20, 21), // eyesLookUpL/R
    (22, 23), // innerBrowRaiserL/R
    (25, 26), // jawSidewaysLeft/Right
    (28, 29), // lidTightenerL/R
    (30, 31), // lipCornerDepressorL/R
    (32, 33), // lipCornerPullerL/R
    (34, 36), // lipFunnelerLB/RB
    (35, 37), // lipFunnelerLT/RT
    (38, 39), // lipPressorL/R
    (40, 41), // lipPuckerL/R
    (42, 43), // lipStretcherL/R
    (44, 46), // lipSuckLB/RB
    (45, 47), // lipSuckLT/RT
    (48, 49), // lipTightenerL/R
    (51, 52), // lowerLipDepressorL/R
    (53, 54), // mouthLeft/Right
    (55, 56), // noseWrinklerL/R
    (57, 58), // outerBrowRaiserL/R
    (59, 60), // upperLidRaiserL/R
    (61, 62), // upperLipRaiserL/R
    (64, 65), // tongueLeft/Right
];
