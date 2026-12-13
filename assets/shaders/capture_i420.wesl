// TSK-1428 : capture du direct sur le GPU. Lit l'image finale de la fenetre (interface comprise),
// la reduit a la taille du flux (moyenne exacte des texels couverts, comme `reduire_en_rgb`) et
// ecrit de l'I420 (plan Y plein, puis U et V au quart) dans un tampon de stockage, avec les
// coefficients d'openh264 (BT.601 plage limitee, troncature) : l'encodeur recoit les memes octets
// que par l'ancien chemin CPU. Reference CPU : `diffusion_capture::convertir_en_i420`.
//
// Une invocation traite un bloc de 8 x 2 pixels de sortie : 4 mots du plan Y (2 par ligne), un mot
// de U et un mot de V. La largeur de sortie est un multiple de 8, la hauteur est paire.
//
// Pas d'import : le fichier est aussi du WGSL valide (valide par naga dans les tests).

struct Parametres {
    // largeur et hauteur de la source, largeur et hauteur de la sortie.
    tailles: vec4<u32>,
    // x : 1 si la vue de la source est sRGB (textureLoad rend du lineaire : on reencode).
    options: vec4<u32>,
}

@group(0) @binding(0) var source: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> sortie: array<u32>;
@group(0) @binding(2) var<uniform> parametres: Parametres;

fn vers_srgb(c: f32) -> f32 {
    if (c <= 0.0031308) {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// Un texel de la source en octets 0..255 (valeurs entieres, comme la capture CPU).
fn texel(x: u32, y: u32) -> vec3<u32> {
    var c = textureLoad(source, vec2<i32>(i32(x), i32(y)), 0).rgb;
    if (parametres.options.x == 1u) {
        c = vec3<f32>(vers_srgb(c.r), vers_srgb(c.g), vers_srgb(c.b));
    }
    return vec3<u32>(round(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)) * 255.0));
}

// Moyenne entiere des texels couverts par le pixel de sortie (x, y).
fn pixel(x: u32, y: u32) -> vec3<u32> {
    let sw = parametres.tailles.x;
    let sh = parametres.tailles.y;
    let cw = parametres.tailles.z;
    let ch = parametres.tailles.w;
    let x0 = x * sw / cw;
    let x1 = min(max((x + 1u) * sw / cw, x0 + 1u), sw);
    let y0 = y * sh / ch;
    let y1 = min(max((y + 1u) * sh / ch, y0 + 1u), sh);
    var somme = vec3<u32>(0u);
    for (var yy = y0; yy < y1; yy = yy + 1u) {
        for (var xx = x0; xx < x1; xx = xx + 1u) {
            somme = somme + texel(xx, yy);
        }
    }
    let n = (x1 - x0) * (y1 - y0);
    return somme / n;
}

fn octet(v: f32) -> u32 {
    return u32(clamp(v, 0.0, 255.0));
}

fn luma(p: vec3<f32>) -> u32 {
    return octet(fma(0.09765625, p.b, fma(0.2578125, p.r, 0.50390625 * p.g)) + 16.0);
}

fn chroma_u(p: vec3<f32>) -> u32 {
    return octet(fma(0.4375, p.b, fma(-0.1484375, p.r, -0.2890625 * p.g)) + 128.0);
}

fn chroma_v(p: vec3<f32>) -> u32 {
    return octet(fma(-0.0703125, p.b, fma(0.4375, p.r, -0.3671875 * p.g)) + 128.0);
}

@compute @workgroup_size(8, 8, 1)
fn principal(@builtin(global_invocation_id) id: vec3<u32>) {
    let cw = parametres.tailles.z;
    let ch = parametres.tailles.w;
    let bx = id.x * 8u;
    let by = id.y * 2u;
    if (bx >= cw || by >= ch) {
        return;
    }
    var y0 = array<u32, 8>();
    var y1 = array<u32, 8>();
    var u = array<u32, 4>();
    var v = array<u32, 4>();
    for (var i = 0u; i < 4u; i = i + 1u) {
        let a = pixel(bx + 2u * i, by);
        let b = pixel(bx + 2u * i + 1u, by);
        let c = pixel(bx + 2u * i, by + 1u);
        let d = pixel(bx + 2u * i + 1u, by + 1u);
        y0[2u * i] = luma(vec3<f32>(a));
        y0[2u * i + 1u] = luma(vec3<f32>(b));
        y1[2u * i] = luma(vec3<f32>(c));
        y1[2u * i + 1u] = luma(vec3<f32>(d));
        let moyenne = vec3<f32>(a + b + c + d) / 4.0;
        u[i] = chroma_u(moyenne);
        v[i] = chroma_v(moyenne);
    }
    let mot_y0 = (by * cw + bx) / 4u;
    let mot_y1 = ((by + 1u) * cw + bx) / 4u;
    sortie[mot_y0] = y0[0] | (y0[1] << 8u) | (y0[2] << 16u) | (y0[3] << 24u);
    sortie[mot_y0 + 1u] = y0[4] | (y0[5] << 8u) | (y0[6] << 16u) | (y0[7] << 24u);
    sortie[mot_y1] = y1[0] | (y1[1] << 8u) | (y1[2] << 16u) | (y1[3] << 24u);
    sortie[mot_y1 + 1u] = y1[4] | (y1[5] << 8u) | (y1[6] << 16u) | (y1[7] << 24u);
    let plan = cw * ch;
    let demi = cw / 2u;
    let mot_u = (plan + (by / 2u) * demi + bx / 2u) / 4u;
    let mot_v = (plan + plan / 4u + (by / 2u) * demi + bx / 2u) / 4u;
    sortie[mot_u] = u[0] | (u[1] << 8u) | (u[2] << 16u) | (u[3] << 24u);
    sortie[mot_v] = v[0] | (v[1] << 8u) | (v[2] << 16u) | (v[3] << 24u);
}
