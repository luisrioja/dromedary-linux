# Dromedary para Linux

[English](README.md)

Reproductor de música nativo para tu servidor [Navidrome](https://www.navidrome.org), con
[Lidarr](https://lidarr.audio) para añadir música nueva y [Audiobookshelf](https://www.audiobookshelf.org) para los
podcasts. Suena sin cortes entre canciones, con letra sincronizada, descargas y radio por internet.

Está hecho en Rust con GTK 4, libadwaita y libmpv. Está pensado para [Omarchy](https://omarchy.org), pero funciona
en cualquier Linux con GTK 4.14 y libadwaita 1.5 o posteriores. En español, inglés, alemán y neerlandés.

![Inicio](docs/home.png)

| Letra sincronizada | Biblioteca | Lidarr |
| --- | --- | --- |
| ![Reproductor con la letra](docs/player.png) | ![Biblioteca](docs/library.png) | ![Novedades](docs/new.png) |

## Instalar

### Arch

Los paquetes van firmados. Dile a pacman que confíe en su clave, una sola vez:

```bash
curl -fsS https://raw.githubusercontent.com/luisrioja/dromedary-linux/main/packaging/dromedary.asc | sudo pacman-key --add -
```

```bash
sudo pacman-key --lsign-key EB69CD5DA1CDB9B54F04E249BD94563802E401F9
```

Después, añade el repositorio a `/etc/pacman.conf`:

```bash
sudo tee -a /etc/pacman.conf <<'EOF'

[dromedary]
SigLevel = Required
Server = https://github.com/luisrioja/dromedary-linux/releases/latest/download
EOF
```

E instala la app. A partir de ahí se actualiza con el resto del sistema:

```bash
sudo pacman -Syu dromedary
```

GitHub compila los paquetes con el código de cada versión, y después se firman en el ordenador de quien mantiene el
proyecto, con una clave que no está en GitHub. Pacman rechaza lo que no esté firmado o lleve otra firma.

### Omarchy

Dile a pacman que confíe en la clave de los paquetes, una sola vez:

```bash
curl -fsS https://raw.githubusercontent.com/luisrioja/dromedary-linux/main/packaging/dromedary.asc | sudo pacman-key --add -
```

```bash
sudo pacman-key --lsign-key EB69CD5DA1CDB9B54F04E249BD94563802E401F9
```

Después, añade el repositorio. Omarchy vuelve a escribir `/etc/pacman.conf` cuando cambias de canal, así que usa el
gancho que trae para esto:

```bash
sudo tee -a /etc/pacman.d/custom-repos.conf <<'EOF'
[dromedary]
SigLevel = Required
Server = https://github.com/luisrioja/dromedary-linux/releases/latest/download
EOF
```

```bash
cp ~/.config/omarchy/hooks/pre-refresh-pacman.d/add-custom-repo{.sample,} && bash ~/.config/omarchy/hooks/pre-refresh-pacman.d/add-custom-repo
```

Omarchy no deja usar `pacman -Syu`, así que actualiza con su propio comando y después instala la app. A partir de ahí,
`omarchy update` también la actualiza:

```bash
omarchy update
```

```bash
sudo pacman -S dromedary
```

### Desde el código, como paquete de Arch

```bash
cd packaging/git && makepkg -si
```

### Otras distribuciones

Solo para tu usuario y sin root (`--uninstall` la quita):

```bash
./install.sh
```

Hacen falta Rust 1.92 o posterior y las cabeceras de GTK 4, libadwaita, libmpv y libsecret; si falta algo, el
script dice qué paquete instalar.

## Omarchy y Hyprland

- **Tema**: la app toma los colores del tema de Omarchy y cambia con él al momento. En Ajustes → Tema se puede
  elegir el del sistema, claro u oscuro, con tu color de acento.
- **Teclas multimedia**: funcionan sin configurar nada, por MPRIS. También los controles de la barra.
- **Atajo**: `SUPER + SHIFT + M` abre Spotify de serie. Para que abra Dromedary, en `~/.config/hypr/bindings.lua`:

  ```lua
  hl.unbind("SUPER + SHIFT + M")
  o.bind("SUPER + SHIFT + M", "Music", "omarchy-launch-or-focus com.luisrioja.Dromedary dromedary")
  ```

  Con la configuración clásica de Hyprland (`.conf`):

  ```
  bindd = SUPER SHIFT, M, Music, exec, dromedary
  ```

## Terminal

Todo se controla también con el comando `dromedary`, útil para atajos y barras. Si la app no está abierta, los
comandos que reproducen la arrancan sin ventana.

| Comando | Qué hace |
| --- | --- |
| `dromedary` | Abre la ventana |
| `dromedary toggle` · `play` · `pause` | Reproduce o pausa; sin nada cargado, sigue donde lo dejaste |
| `dromedary next` · `previous` · `skip ±30` | Canción siguiente o anterior, o saltar segundos |
| `dromedary volume 60` · `volume +5` | Volumen de la app |
| `dromedary shuffle` · `repeat` · `favorite` | Aleatorio, repetir, me encanta |
| `dromedary playlist "Desierto" --shuffle` | Reproduce una playlist |
| `dromedary shuffle-library` | 100 canciones al azar |
| `dromedary station "Radio 3"` | Pone una emisora |
| `dromedary open search` | Abre una pantalla: `nowplaying`, `home`, `new`, `downloads`, `radio`, `podcasts`, `library`, `search` |
| `dromedary continue [dispositivo]` | Sigue aquí con lo que suena en otro de tus dispositivos |
| `dromedary status` | Lo que suena, en JSON |

## Teclado

| Tecla | Acción |
| --- | --- |
| `Espacio` | Reproducir o pausar |
| `Ctrl` + `←` / `→` | Anterior / siguiente |
| `Ctrl` + `Alt` + `←` / `→` | −15 s / +30 s |
| `Ctrl` + `↑` / `↓` | Volumen |
| `Ctrl` + `S` / `R` | Aleatorio / repetir |
| `Ctrl` + `P` | Abrir o cerrar el reproductor |
| `Ctrl` + `1`…`5` | Inicio, Novedades, Radio, Biblioteca, Buscar |
| `Ctrl` + `F` | Buscar |
| `Ctrl` + `B` | Barra lateral |
| `Ctrl` + `,` | Ajustes |
| `F5` | Actualizar |
| `Ctrl` + `W` | Cerrar la ventana; la música sigue |
| `Ctrl` + `Q` | Salir |

## Tus otros dispositivos

Si Dromedary suena en otro ordenador, un iPhone o un Mac con la misma cuenta de Navidrome, aquí aparece «Sonando en
iPhone», con un botón para seguir en este equipo, en el mismo segundo y con la misma cola. El otro se pausa solo a los
pocos segundos. Funciona desde cualquier sitio, sin más cuentas ni servidores que tu Navidrome (una versión reciente:
comprobado con la 0.66).

Quien tenga cuenta en tu Navidrome puede ver lo que escuchas y el nombre del dispositivo. En Ajustes → Reproducción
puedes cambiar el nombre o apagar la función.

Cómo funciona, y lo que viene después, está en [`docs/devices.md`](docs/devices.md) (en inglés).

## Avisos de podcasts

Con la app abierta, avisa de los episodios nuevos de los programas que tengan la campana puesta. Para que avise
también con la app cerrada:

```bash
systemctl --user enable --now dromedary-podcasts.timer
```

## Dónde guarda las cosas

- Ajustes: `~/.config/dromedary/config.toml`
- Contraseñas: en el llavero del sistema (gnome-keyring, KWallet o KeePassXC). Si no hay ninguno, en
  `~/.local/share/dromedary/secrets.toml`, que solo puede leer tu usuario.
- Canciones descargadas: `~/.local/share/dromedary/downloads`
- Carátulas: `~/.cache/dromedary`, con límite de tamaño

## Desarrollo

```bash
cargo run
```

```bash
cargo test
```

- `src/api/`: clientes de Navidrome, Lidarr y Audiobookshelf.
- `src/player/`: libmpv, cola, letras y MPRIS.
- `src/app/`: estado, favoritos, descargas, sesión, tema y comandos.
- `src/ui/`: ventana y pantallas. Las listas y cuadrículas solo crean las filas que se ven.
- `docs/devices.md`: cómo ven y continúan las apps la música de las demás. En `tests/fixtures/devices.json` están los casos
  que todas tienen que pasar.
- `i18n/strings.json`: los textos. La clave es el texto en español, y los tests avisan si falta alguna traducción.
- `dev/make_library.py` genera una biblioteca de prueba para un Navidrome local, y `dev/mock_servers.py` imita a
  Lidarr y Audiobookshelf.

`dromedary --demo` abre la app con el servidor público de demostración de Navidrome, sin tocar tus ajustes.

### Publicar una versión

1. Cambia `version` en `Cargo.toml` y añade la versión a `data/com.luisrioja.Dromedary.metainfo.xml`.
2. Sube una etiqueta con el mismo número, por ejemplo `v1.1.0`.
3. Cuando GitHub termine, fírmala con `packaging/sign.sh 1.1.0`. Hasta entonces es un borrador que nadie ve.

GitHub pasa los tests, compila el paquete en un Arch limpio y prepara la versión, que es también el repositorio de
pacman. La clave que la firma está solo en el ordenador de quien mantiene el proyecto.

Con el secreto `AUR_SSH_KEY` lo publica además en AUR. Contiene la clave privada de una pareja creada solo para esto;
la pública va en la cuenta de AUR.

## Licencia

[GPL-3.0 o posterior](LICENSE). Los iconos son de [Lucide](https://lucide.dev), con
[licencia ISC](data/icons/LICENSE.lucide). Los archivos de `packaging/aur` tienen licencia
[0BSD](packaging/aur/LICENSE), como pide Arch.
