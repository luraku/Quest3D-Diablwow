package fr.quest3d;

import android.os.Bundle;
import android.system.ErrnoException;
import android.system.Os;
import android.view.SurfaceView;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;

import com.google.androidgamesdk.GameActivity;

/** TSK-1002 : charge la bibliotheque Rust (`libquest3d.so`, `android_main`) et passe en plein ecran. */
public class MainActivity extends GameActivity {
    static {
        System.loadLibrary("quest3d");
    }

    /** TSK-1107 : defaut et borne basse de l'echelle de rendu (memes valeurs que src/echelle_rendu.rs). */
    private static final float ECHELLE_DEFAUT = 0.5f;
    private static final float ECHELLE_MIN = 0.25f;

    private float echelle = 1f;
    /** Derniere taille imposee a la surface (0 : aucune), pour ne pas la reposer a chaque mise en page. */
    private int largeurImposee;
    private int hauteurImposee;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        // TSK-1103 : options du client (`--solo`...) passees par l'Intent : `adb shell am start
        // -n fr.quest3d/.MainActivity --es args "--solo"`, ou l'ecran de demarrage (TSK-1105).
        // Posees avant `super.onCreate`, qui demarre le fil natif (`android_main`).
        String args = getIntent() != null ? getIntent().getStringExtra("args") : null;
        poser("QUEST3D_ARGS", args);
        // TSK-1105 : serveur choisi sur l'ecran de demarrage (`hote:port`).
        poser("QUEST3D_SERVEUR", getIntent() != null ? getIntent().getStringExtra("serveur") : null);
        // Mode Cata 4.4 (ecran de demarrage) : protocole, client CASC et port REST du serveur Battle.net.
        for (String[] v : new String[][] {{"protocole", "QUEST3D_PROTOCOLE"}, {"casc_client", "QUEST3D_CASC_CLIENT"}, {"rest_port", "QUEST3D_REST_PORT"}}) {
            poser(v[1], getIntent() != null ? getIntent().getStringExtra(v[0]) : null);
        }
        // TSK-1430 : variables libres pour le diagnostic (`--es env "WGPU_SETTINGS_PRIO=webgpu;RUST_LOG=info"`).
        String env = getIntent() != null ? getIntent().getStringExtra("env") : null;
        if (env != null) {
            for (String kv : env.split(";")) {
                int i = kv.indexOf('=');
                if (i > 0) {
                    poser(kv.substring(0, i).trim(), kv.substring(i + 1).trim());
                }
            }
        }
        // TSK-1107 : echelle de rendu (extra `echelle_rendu`, sinon variable deja posee, sinon 0,5),
        // posee normalisee pour que le Rust (src/echelle_rendu.rs) lise la meme valeur.
        String demandee = getIntent() != null ? getIntent().getStringExtra("echelle_rendu") : null;
        echelle = echelle(demandee != null ? demandee : Os.getenv("QUEST3D_ECHELLE_RENDU"));
        poser("QUEST3D_ECHELLE_RENDU", Float.toString(echelle));
        super.onCreate(savedInstanceState);
        getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        cacherLesBarres();
        SurfaceView surface = chercherSurface(getWindow().getDecorView());
        if (surface == null) {
            android.util.Log.w("quest3d", "echelle de rendu " + echelle + " non appliquee : SurfaceView introuvable");
        } else if (echelle < 1f) {
            // La vue garde la taille de l'ecran (les doigts restent en pixels de l'ecran) ; seule la
            // surface est reduite, le compositeur l'agrandit.
            ViewGroup.LayoutParams lp = surface.getLayoutParams();
            if (lp != null && (lp.width != ViewGroup.LayoutParams.MATCH_PARENT || lp.height != ViewGroup.LayoutParams.MATCH_PARENT)) {
                lp.width = ViewGroup.LayoutParams.MATCH_PARENT;
                lp.height = ViewGroup.LayoutParams.MATCH_PARENT;
                surface.setLayoutParams(lp);
            }
            surface.addOnLayoutChangeListener((v, l, t, r, b, ol, ot, or, ob) -> appliquerEchelle((SurfaceView) v, r - l, b - t));
            if (surface.getWidth() > 0) {
                appliquerEchelle(surface, surface.getWidth(), surface.getHeight());
            }
        }
    }

    /** Meme lecture que `echelle_rendu::lire` : virgule ou point, illisible -> defaut, borne [0,25 ; 1]. */
    static float echelle(String brute) {
        if (brute == null) {
            return ECHELLE_DEFAUT;
        }
        try {
            float e = Float.parseFloat(brute.trim().replace(',', '.'));
            if (Float.isNaN(e)) {
                return ECHELLE_DEFAUT;
            }
            return Math.max(ECHELLE_MIN, Math.min(1f, e));
        } catch (NumberFormatException ex) {
            return ECHELLE_DEFAUT;
        }
    }

    /** La surface de rendu de `GameActivity` (premiere `SurfaceView` sous la vue donnee). */
    private static SurfaceView chercherSurface(View vue) {
        if (vue instanceof SurfaceView) {
            return (SurfaceView) vue;
        }
        if (vue instanceof ViewGroup) {
            ViewGroup groupe = (ViewGroup) vue;
            for (int i = 0; i < groupe.getChildCount(); i++) {
                SurfaceView s = chercherSurface(groupe.getChildAt(i));
                if (s != null) {
                    return s;
                }
            }
        }
        return null;
    }

    /**
     * TSK-1107 : tampons de la surface a `echelle` fois la taille de la vue (3120x1440 -> 1560x720) ;
     * `surfaceChanged` rapporte la taille reduite a `GameActivity`, donc a winit et a Bevy.
     * Arrondi identique a `echelle_rendu::taille_de_surface`.
     */
    private void appliquerEchelle(SurfaceView surface, int largeurVue, int hauteurVue) {
        if (largeurVue <= 0 || hauteurVue <= 0) {
            return;
        }
        int l = Math.max(1, Math.round(largeurVue * echelle));
        int h = Math.max(1, Math.round(hauteurVue * echelle));
        if (l == largeurImposee && h == hauteurImposee) {
            return;
        }
        largeurImposee = l;
        hauteurImposee = h;
        android.util.Log.i("quest3d", "echelle de rendu " + echelle + " : vue " + largeurVue + "x" + hauteurVue + ", surface " + l + "x" + h);
        surface.getHolder().setFixedSize(l, h);
    }

    private static void poser(String nom, String valeur) {
        if (valeur == null) {
            return;
        }
        try {
            Os.setenv(nom, valeur, true);
        } catch (ErrnoException e) {
            android.util.Log.w("quest3d", nom + " non pose", e);
        }
    }

    @Override
    public void onWindowFocusChanged(boolean hasFocus) {
        super.onWindowFocusChanged(hasFocus);
        if (hasFocus) {
            cacherLesBarres();
        }
    }

    private void cacherLesBarres() {
        View decor = getWindow().getDecorView();
        decor.setSystemUiVisibility(
            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                | View.SYSTEM_UI_FLAG_FULLSCREEN);
    }
}
