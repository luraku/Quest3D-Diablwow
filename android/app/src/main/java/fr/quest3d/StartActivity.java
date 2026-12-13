package fr.quest3d;

import android.app.Activity;
import android.app.ActivityManager;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.os.Bundle;
import android.text.InputType;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.ArrayAdapter;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.RadioButton;
import android.widget.RadioGroup;
import android.widget.ScrollView;
import android.widget.Spinner;
import android.widget.TextView;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/**
 * TSK-1105 : ecran de demarrage, a la place du launcher du bureau (qui lance le client comme un
 * autre processus, ce qu'Android n'autorise pas). On y choisit le mode (serveur ou partie solo sur
 * le telephone), le serveur, la zone et les bots du solo, des options libres ; « Jouer » lance
 * {@link MainActivity} avec les extras `args` et `serveur` (cf. src/arguments.rs et
 * `QUEST3D_SERVEUR` dans src/connection.rs), et `echelle_rendu` (TSK-1107, src/echelle_rendu.rs).
 * Les reglages fins restent dans les options du jeu.
 */
public class StartActivity extends Activity {
    private static final String PREFS = "demarrage";
    /** Dossier des bases du solo (scripts/android/pousser.sh). */
    private static final String BASES = "/sdcard/Quest3D/tests_data/acore";

    private RadioButton solo;
    /** TSK-1157 : partie solo en mode survie (`--solo --survie`), comme la carte « Mode survie » du lanceur. */
    private RadioButton survie;
    private RadioButton cata;
    private EditText rest;
    private EditText hote;
    private EditText port;
    private Spinner zone;
    private EditText bots;
    private EditText options;
    private EditText echelle;

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        SharedPreferences p = getSharedPreferences(PREFS, MODE_PRIVATE);

        LinearLayout colonne = new LinearLayout(this);
        colonne.setOrientation(LinearLayout.VERTICAL);
        colonne.setPadding(64, 40, 64, 40);
        colonne.setBackgroundColor(Color.rgb(18, 20, 28));

        TextView titre = texte("Quest3D", 30);
        titre.setGravity(Gravity.CENTER);
        colonne.addView(titre);

        RadioGroup mode = new RadioGroup(this);
        mode.setOrientation(RadioGroup.HORIZONTAL);
        RadioButton serveur = radio("Serveur");
        solo = radio("Partie solo (sur le telephone)");
        survie = radio("Mode survie");
        cata = radio("Cata 4.4");
        mode.addView(serveur);
        // TSK-1450 : seulement si la bibliotheque a Cata (feature `mobile-cata`, scripts/android/build.sh).
        if (BuildConfig.CATA) {
            mode.addView(cata);
        }
        mode.addView(solo);
        mode.addView(survie);
        colonne.addView(mode);

        hote = champ("Serveur (hote)", p.getString("hote", "127.0.0.1"), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        port = champ("Port", p.getString("port", "3724"), InputType.TYPE_CLASS_NUMBER);
        colonne.addView(ligne(hote, port));
        // Cata : port REST de Battle.net (8081 par defaut, 8082 sur le serveur de l'utilisateur).
        rest = champ("Port REST Battle.net (Cata)", p.getString("rest", "8082"), InputType.TYPE_CLASS_NUMBER);
        colonne.addView(rest);

        zone = new Spinner(this);
        List<String> zones = zones();
        zone.setAdapter(new ArrayAdapter<>(this, android.R.layout.simple_spinner_dropdown_item, zones));
        int choisie = zones.indexOf(p.getString("zone", "elwynn"));
        if (choisie >= 0) {
            zone.setSelection(choisie);
        }
        bots = champ("Bots", p.getString("bots", "0"), InputType.TYPE_CLASS_NUMBER);
        colonne.addView(ligne(zone, bots));

        options = champ("Options (ex. --data-source mpq)", p.getString("options", ""), InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        colonne.addView(options);

        // TSK-1107 : resolution de rendu (0,5 = moitie de l'ecran dans chaque dimension, 1 = natif).
        echelle = champ("Resolution de rendu (0.5 ; 1 = native)", p.getString("echelle", "0.5"), InputType.TYPE_CLASS_NUMBER | InputType.TYPE_NUMBER_FLAG_DECIMAL);
        colonne.addView(echelle);

        Button jouer = new Button(this);
        jouer.setText("Jouer");
        jouer.setOnClickListener(v -> jouer());
        colonne.addView(jouer);

        mode.setOnCheckedChangeListener((g, id) -> majVisibilite());
        if (BuildConfig.CATA && p.getBoolean("cata", false)) {
            cata.setChecked(true);
        } else if (p.getBoolean("survie", false)) {
            survie.setChecked(true);
        } else if (p.getBoolean("solo", false)) {
            solo.setChecked(true);
        } else {
            serveur.setChecked(true);
        }
        majVisibilite();

        ScrollView defilement = new ScrollView(this);
        defilement.setBackgroundColor(Color.rgb(18, 20, 28));
        defilement.addView(colonne);
        setContentView(defilement);
    }

    private void majVisibilite() {
        boolean s = solo.isChecked() || survie.isChecked();
        ((View) hote.getParent()).setVisibility(s ? View.GONE : View.VISIBLE);
        ((View) zone.getParent()).setVisibility(s ? View.VISIBLE : View.GONE);
        rest.setVisibility(cata.isChecked() ? View.VISIBLE : View.GONE);
    }

    private void jouer() {
        String z = zone.getSelectedItem() != null ? zone.getSelectedItem().toString() : "elwynn";
        String b = bots.getText().toString().trim();
        String o = options.getText().toString().trim();
        getSharedPreferences(PREFS, MODE_PRIVATE).edit()
            .putBoolean("solo", solo.isChecked())
            .putBoolean("survie", survie.isChecked())
            .putBoolean("cata", cata.isChecked())
            .putString("rest", rest.getText().toString().trim())
            .putString("hote", hote.getText().toString().trim())
            .putString("port", port.getText().toString().trim())
            .putString("zone", z)
            .putString("bots", b)
            .putString("options", o)
            .putString("echelle", echelle.getText().toString().trim())
            .apply();

        StringBuilder args = new StringBuilder();
        Intent jeu = new Intent(this, MainActivity.class);
        if (solo.isChecked() || survie.isChecked()) {
            args.append("--solo --solo-zone ").append(z);
            if (!b.isEmpty() && !b.equals("0")) {
                args.append(" --solo-bots ").append(b);
            }
            if (survie.isChecked()) {
                args.append(" --survie");
            }
        } else {
            String h = hote.getText().toString().trim();
            String pt = port.getText().toString().trim();
            if (!h.isEmpty()) {
                jeu.putExtra("serveur", pt.isEmpty() ? h : h + ":" + pt);
            }
            if (cata.isChecked()) {
                // Le client Cata doit etre pousse dans /sdcard/Quest3D/cata (scripts/android/pousser.sh --cata).
                jeu.putExtra("protocole", "4.4.2");
                jeu.putExtra("casc_client", "/sdcard/Quest3D/cata");
                jeu.putExtra("rest_port", rest.getText().toString().trim());
            } else {
                jeu.putExtra("protocole", "3.3.5");
            }
        }
        if (!o.isEmpty()) {
            args.append(' ').append(o);
        }
        jeu.putExtra("args", args.toString().trim());
        String e = echelle.getText().toString().trim();
        if (!e.isEmpty()) {
            jeu.putExtra("echelle_rendu", e);
        }
        // TSK-1430 : une partie precedente (finie, ou figee apres une panique) occupe encore le processus du jeu,
        // ou winit ne peut pas recreer sa boucle (« RecreationAttempt ») : on le termine avant d en lancer une.
        ActivityManager am = (ActivityManager) getSystemService(ACTIVITY_SERVICE);
        if (am.getRunningAppProcesses() != null) {
            for (ActivityManager.RunningAppProcessInfo p : am.getRunningAppProcesses()) {
                if (p.processName.equals(getPackageName() + ":jeu")) {
                    android.os.Process.killProcess(p.pid);
                }
            }
        }
        // TSK-1430 : une tache neuve, sinon Android rouvre l'ancienne tache du jeu avec son intent d'origine (sans les
        // options choisies) : on retombait sur l'ecran de connexion.
        jeu.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_CLEAR_TASK);
        startActivity(jeu);
        finish();
    }

    /** Les zones dont la base est sur le telephone ; elwynn par defaut si le dossier est vide. */
    private List<String> zones() {
        List<String> z = new ArrayList<>();
        File[] f = new File(BASES).listFiles();
        if (f != null) {
            for (File x : f) {
                // La base complete (survie, toutes les cartes) n'est pas une zone : le serveur la prend d'office.
                if (x.getName().endsWith(".sqlite") && !x.getName().equals("monde_complet.sqlite")) {
                    z.add(x.getName().substring(0, x.getName().length() - ".sqlite".length()));
                }
            }
        }
        if (z.isEmpty()) {
            z.add("elwynn");
        }
        return z;
    }

    private TextView texte(String t, float taille) {
        TextView v = new TextView(this);
        v.setText(t);
        v.setTextSize(taille);
        v.setTextColor(Color.rgb(240, 200, 90));
        v.setPadding(0, 8, 0, 16);
        return v;
    }

    private RadioButton radio(String t) {
        RadioButton r = new RadioButton(this);
        r.setText(t);
        r.setTextColor(Color.WHITE);
        r.setId(View.generateViewId());
        return r;
    }

    private EditText champ(String indice, String valeur, int type) {
        EditText e = new EditText(this);
        e.setHint(indice);
        e.setText(valeur);
        e.setInputType(type);
        e.setTextColor(Color.WHITE);
        e.setHintTextColor(Color.GRAY);
        e.setSingleLine(true);
        return e;
    }

    private LinearLayout ligne(View a, View b) {
        LinearLayout l = new LinearLayout(this);
        l.setOrientation(LinearLayout.HORIZONTAL);
        l.addView(a, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 3f));
        l.addView(b, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f));
        return l;
    }
}
