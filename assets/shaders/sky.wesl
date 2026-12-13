import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

struct SkyMaterial {
    zenith_color: vec4<f32>,
    mid_color: vec4<f32>,
    horizon_color: vec4<f32>,
    nadir_color: vec4<f32>,
    sun_direction: vec4<f32>,
    sun_color: vec4<f32>,
    cloud_color: vec4<f32>,
    cloud_params: vec4<f32>, // x: density, y: wind_offset, z: ambient, w: sun_intensity
    eclair: vec4<f32>, // TSK-782 : x intensite du trait, y azimut, z graine de forme, w flash
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0)
var<uniform> sky: SkyMaterial;

// TSK-1451 : bruit des nuages, ecrit pour Quest3D. Hachage entier PCG 2D (Jarzynski et Olano, « Hash Functions for
// GPU Rendering », JCGT 2020), bruit de valeur a interpolation d'Hermite, somme fractale (fBm) a cinq octaves.
fn pcg2d(v_in: vec2<u32>) -> vec2<u32> {
    var v = v_in * 1664525u + 1013904223u;
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    v.x += v.y * 1664525u;
    v.y += v.x * 1664525u;
    v = v ^ (v >> vec2<u32>(16u));
    return v;
}

// Valeur pseudo-aleatoire dans [0, 1] attachee a un coin entier de la grille.
fn valeur_du_coin(c: vec2<f32>) -> f32 {
    let h = pcg2d(vec2<u32>(vec2<i32>(c) + vec2<i32>(32768)));
    return f32(h.x & 0xffffu) / 65535.0;
}

fn bruit_de_valeur(p: vec2<f32>) -> f32 {
    let c = floor(p);
    let f = p - c;
    let lisse = f * f * (3.0 - 2.0 * f);
    let bas = mix(valeur_du_coin(c), valeur_du_coin(c + vec2<f32>(1.0, 0.0)), lisse.x);
    let haut = mix(valeur_du_coin(c + vec2<f32>(0.0, 1.0)), valeur_du_coin(c + vec2<f32>(1.0, 1.0)), lisse.x);
    return mix(bas, haut, lisse.y);
}

// Somme fractale : chaque octave double presque la frequence (2.07), pese 0.52 de la precedente et tourne de 30
// degres pour casser l'alignement de la grille. Resultat dans [0, 1] environ.
fn fbm_nuages(p_in: vec2<f32>) -> f32 {
    let tour = mat2x2<f32>(0.866, 0.5, -0.5, 0.866);
    var p = p_in;
    var somme = 0.0;
    var poids = 0.5;
    var total = 0.0;
    for (var octave = 0; octave < 5; octave = octave + 1) {
        somme += poids * bruit_de_valeur(p);
        total += poids;
        p = tour * p * 2.07 + vec2<f32>(17.3, 9.1);
        poids *= 0.52;
    }
    return somme / total;
}

// TSK-782 : champ d'etoiles procedural. Une cellule de la sphere celeste porte au
// plus une etoile, de position, de taille et d'eclat tires du hachage de la cellule.
fn hash3(p: vec3<f32>) -> vec3<f32> {
    var q = vec3<f32>(
        dot(p, vec3<f32>(127.1, 311.7, 74.7)),
        dot(p, vec3<f32>(269.5, 183.3, 246.1)),
        dot(p, vec3<f32>(113.5, 271.9, 124.6))
    );
    return fract(sin(q) * 43758.5453);
}

fn etoiles(dir: vec3<f32>, temps: f32) -> f32 {
    var total = 0.0;
    // Deux echelles : de nombreuses petites etoiles et quelques brillantes.
    for (var niveau = 0; niveau < 2; niveau = niveau + 1) {
        let echelle = select(70.0, 190.0, niveau == 0);
        let seuil = select(0.9935, 0.975, niveau == 0);
        let p = dir * echelle;
        let cellule = floor(p);
        let h = hash3(cellule);
        if h.x > seuil {
            let centre = cellule + 0.25 + 0.5 * h.yzx;
            let d = length(p - centre);
            let rayon = select(0.16, 0.10, niveau == 0);
            let pointe = smoothstep(rayon, 0.0, d);
            let scintille = 0.65 + 0.35 * sin(temps * 6.0 + h.y * 40.0);
            total += pointe * scintille * (0.55 + 0.45 * h.z);
        }
    }
    return total;
}

// TSK-782 : trait d'eclair. Ligne brisee verticale du sol (h = 0) a la base des nuages (h = 0,45),
// centree sur l'azimut de l'eclair : decalages lateraux tires par segment (8 segments) plus un
// tremblement fin, coeur net et halo.
fn hash1(x: f32) -> f32 {
    return fract(sin(x * 127.1 + 11.7) * 43758.5453);
}

fn ecart_d_azimut(dir: vec3<f32>, azimut: f32) -> f32 {
    let a = atan2(dir.z, dir.x);
    var d = a - azimut;
    d = d - 6.2831853 * round(d / 6.2831853);
    return d;
}

fn trait_d_eclair(dir: vec3<f32>, azimut: f32, graine: f32) -> f32 {
    let h = dir.y;
    if h < 0.0 || h > 0.45 {
        return 0.0;
    }
    let da = ecart_d_azimut(dir, azimut);
    if abs(da) > 0.25 {
        return 0.0;
    }
    let t = 1.0 - h / 0.45; // 0 en haut (nuage), 1 au sol
    let s = t * 8.0;
    let i = floor(s);
    let f = fract(s);
    // Le trait part du point d'attache (decalage nul en haut) et s'ecarte en descendant.
    let o0 = (hash1(i + graine) - 0.5) * min(i, 3.0);
    let o1 = (hash1(i + 1.0 + graine) - 0.5) * min(i + 1.0, 3.0);
    let fin = (hash1(floor(t * 40.0) + graine * 3.1) - 0.5) * 0.004;
    let decalage = mix(o0, o1, f) * 0.03 + fin;
    let d = abs(da - decalage);
    let coeur = 1.0 - smoothstep(0.0015, 0.0035, d);
    let halo = exp(-d / 0.012) * 0.35;
    // Fondu en haut (dans le nuage) et pres de l'horizon (brume).
    let fondu = smoothstep(0.0, 0.08, t) * smoothstep(0.0, 0.03, h);
    return (coeur + halo) * fondu;
}

@fragment
fn fragment(in: VertexOutput) -> @location(0) vec4<f32> {
    let dir = normalize(in.world_position.xyz - view.world_position);
    let h = dir.y; // Bevy Y is up

    // 1. 3-band vertical gradient: nadir -> horizon -> mid -> zenith.
    var color: vec3<f32>;
    if h >= 0.0 {
        let low = mix(sky.horizon_color.rgb, sky.mid_color.rgb, clamp(h / 0.35, 0.0, 1.0));
        color = mix(low, sky.zenith_color.rgb, clamp((h - 0.35) / 0.65, 0.0, 1.0));
    } else {
        color = mix(sky.horizon_color.rgb, sky.nadir_color.rgb, clamp(-h / 0.5, 0.0, 1.0));
    }

    // 2. Rayleigh-like warm glow near the sun
    let sun_dir = normalize(sky.sun_direction.xyz);
    let sun_dot = clamp(dot(dir, sun_dir), 0.0, 1.0);
    let horizon_warmth = 1.0 - clamp(abs(h) / 0.3, 0.0, 1.0);
    color += sky.sun_color.rgb * pow(sun_dot, 8.0) * 0.3 * (1.0 + horizon_warmth);

    // 2 bis. Aube et crepuscule (TSK-1453) : soleil proche de l'horizon (de 15 deg dessous a 17 deg dessus),
    // lueur orangee basse, large, plus forte du cote du soleil ; nulle en plein jour et en pleine nuit.
    let rasant = smoothstep(-0.26, -0.06, sun_dir.y) * (1.0 - smoothstep(0.1, 0.3, sun_dir.y));
    let chaud = mix(sky.sun_color.rgb, vec3<f32>(1.0, 0.55, 0.25), 0.6);
    let cote_soleil = pow(clamp(dot(normalize(dir.xz + vec2<f32>(1e-4, 0.0)), normalize(sun_dir.xz + vec2<f32>(1e-4, 0.0))), 0.0, 1.0), 2.0);
    color += chaud * rasant * (0.15 + 0.45 * cote_soleil) * (0.3 + 0.7 * horizon_warmth) * select(0.6, 1.0, h >= 0.0);

    // 3. Two-lobe sun disk
    color += sky.sun_color.rgb * pow(sun_dot, 256.0) * 3.0;
    color += sky.sun_color.rgb * pow(sun_dot, 64.0) * 0.6;

    // 3 bis. Etoiles : seulement la nuit (soleil sous l'horizon), pleines quand il
    // est bien couche, estompees a l'aube et au crepuscule ; effacees par les
    // nuages (dessines apres) et pres de l'horizon (brume).
    let nuit = smoothstep(0.02, -0.22, sun_dir.y);
    if nuit > 0.0 && h > 0.02 {
        let temps = sky.cloud_params.y * 60.0;
        let voile = smoothstep(0.02, 0.25, h);
        color += vec3<f32>(0.85, 0.9, 1.0) * etoiles(dir, temps) * nuit * voile * 1.4;
    }

    // 4. Nuages (TSK-1451, composition propre a Quest3D) : un champ de cumulus deforme une fois par lui-meme
    // (deformation de domaine), une couche de cirrus etires, eclaires par l'epaisseur traversee vers le soleil
    // (attenuation de Beer-Lambert).
    var voile_nuageux = 0.0;
    if h > 0.0 {
        let densite = sky.cloud_params.x;
        let derive = sky.cloud_params.y;
        let ambiance = clamp(sky.cloud_params.z, 0.45, 0.85);
        let soleil = sky.cloud_params.w;

        // Plan des nuages : le rayon est ramene sur un plan horizontal, plus etire pres de l'horizon.
        let plan = dir.xz / (h + 0.1);
        let vent = vec2<f32>(derive, derive * 0.55);

        let p = plan * 0.75 + vent;
        let deformation = vec2<f32>(fbm_nuages(p * 0.6 + vec2<f32>(3.1, 7.7)), fbm_nuages(p * 0.6 + vec2<f32>(11.4, 2.6)));
        let forme = fbm_nuages(p + (deformation - 0.5) * 1.6);
        // Plus la densite monte, plus le seuil de la forme descend : le ciel se couvre.
        let seuil = mix(0.62, 0.40, densite);
        let detail = fbm_nuages(plan * 2.7 + vent * 1.5 + deformation * 0.8);
        let cumulus = smoothstep(seuil, seuil + 0.16, forme) * mix(0.65, 1.0, smoothstep(0.3, 0.7, detail));

        let fils = vec2<f32>(plan.x * 0.28, plan.y * 1.7) + vent * 1.9 + vec2<f32>(5.5, 1.9);
        let cirrus = smoothstep(0.52, 0.78, fbm_nuages(fils)) * 0.4 * (0.3 + 0.7 * densite);

        var nuage = clamp(cumulus + cirrus * (1.0 - cumulus), 0.0, 1.0);
        nuage *= clamp(densite * 1.7, 0.0, 1.0);
        nuage *= smoothstep(0.0, 0.1, h);

        if nuage > 0.005 {
            let hauteur_soleil = clamp(sun_dir.y, 0.0, 1.0);
            // Epaisseur rencontree en remontant vers le soleil : plus elle est forte, plus le nuage est sombre.
            let vers_soleil = fbm_nuages(p + (deformation - 0.5) * 1.6 + sun_dir.xz * 0.3);
            let epaisseur = max(vers_soleil - seuil, 0.0) * 4.0;
            let transmis = exp(-epaisseur * 1.8);
            let teinte = sky.cloud_color.rgb;
            let ombre = teinte * ambiance * 0.8;
            let lumiere = teinte * (ambiance + soleil * 0.9 * hauteur_soleil);
            var rgb = mix(ombre, lumiere, mix(0.35, 1.0, transmis)) * mix(1.0, 0.72, cumulus);

            // Contre-jour : les bords minces s'eclairent face au soleil.
            let diffusion = pow(sun_dot, 6.0) * soleil * hauteur_soleil;
            let bord = smoothstep(0.0, 0.3, nuage) * (1.0 - smoothstep(0.3, 0.9, nuage));
            rgb += vec3<f32>(1.0, 0.95, 0.87) * (1.0 - cumulus * 0.8 + bord) * diffusion * 0.9;
            // Soleil rasant (TSK-1453) : le dessous et les bords des nuages prennent la couleur de l'aube au lieu
            // de rester gris (le terme du soleil ci-dessus s'annule quand il est sur l'horizon).
            rgb += chaud * rasant * (0.25 + 0.75 * cote_soleil) * (0.55 + 0.45 * bord) * mix(1.0, 0.7, cumulus);

            let alpha = clamp(nuage * 1.3, 0.0, 0.95);
            color = mix(color, rgb, alpha);
            voile_nuageux = alpha;
        }
    }

    // 5. TSK-782 : eclair d'orage. Le flash eclaire surtout les nuages, davantage du cote de l'eclair ;
    // le trait est dessine sous la base des nuages. A eclair nul, rien n'est ajoute.
    let eclair = sky.eclair;
    if eclair.w > 0.0 || eclair.x > 0.0 {
        let da = ecart_d_azimut(dir, eclair.y);
        let cote = 0.45 + 0.55 * pow(max(cos(da), 0.0), 3.0);
        let teinte = vec3<f32>(0.72, 0.80, 1.0);
        color += teinte * eclair.w * cote * (0.25 + 0.75 * voile_nuageux) * select(0.0, 1.0, h > -0.05);
        color += teinte * 1.6 * eclair.x * trait_d_eclair(dir, eclair.y, eclair.z);
    }

    return vec4<f32>(color, 1.0);
}
