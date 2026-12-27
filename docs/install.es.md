<picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-install-small.es.svg">
  <img src="images/guide/cover-install.es.svg" alt="Guía: Instalar. Descárgala, ábrela y aparece en tu navegador." width="100%">
</picture>

<p align="center">

[English](install.md) · [Guía](README.es.md)

</p>

<p align="center">
<a href="https://github.com/0GMou/platform/releases/latest/download/platform-windows-x86-64.msi"><img src="images/guide/card-windows.es.svg" alt="Descargar para Windows. Instalador .msi" width="468"></a>
<a href="https://github.com/0GMou/platform/releases/latest/download/platform-linux-x86-64.tar.gz"><img src="images/guide/card-linux.es.svg" alt="Descargar para Linux. Archivo .tar.gz" width="468"></a>
</p>

## En Windows

1. Descarga `platform-windows-x86-64.msi` de la [última versión](https://github.com/0GMou/platform/releases/latest).
2. Ábrelo y sigue sus pasos.
3. Abre la aplicación desde el menú Inicio. Aparece en tu navegador.

> El programa todavía no está firmado, así que Windows puede avisar de que no lo conoce. Qué hacer está en [Windows no abre el programa](problems.es.md#windows-no-abre-el-programa).

## En Linux

1. Descarga `platform-linux-x86-64.tar.gz` de la [última versión](https://github.com/0GMou/platform/releases/latest).
2. Descomprímelo y ejecuta `./install.sh` con tu usuario, sin `sudo`.
3. Abre la aplicación desde el menú de tu escritorio. Aparece en tu navegador.

## Actualizar

Cuando hay una versión nueva, la aplicación lo dice en **Inicio**. Instálala encima, con los mismos pasos. Tu progreso se conserva.

Las certificaciones se actualizan aparte, desde la propia aplicación. En **Ajustes** eliges si lo hacen solas.

## Dónde están tus datos

| Sistema | Carpeta |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

Para llevarte tu progreso a otro equipo, usa **Ajustes**, **Guardar una copia**, y en el otro **Recuperar una copia**. Es un solo archivo, sin claves ni el material de las certificaciones, que se descarga de nuevo.

## Desinstalar

1. En la aplicación, elige **Ajustes**, **Borrar todo**. Borra los laboratorios de este equipo, de tu servidor y de la nube, y después tus datos. **No se puede deshacer:** si quieres conservar tu progreso, guarda antes una copia.
2. Desinstala el programa. En Windows, desde **Configuración**, **Aplicaciones**. En Linux, con `~/.local/opt/learning-platform/install.sh --uninstall`.

> **Cuidado.** Si te saltas el primer paso, tu progreso se queda en la carpeta de los datos, por si vuelves. Pero las máquinas de tus laboratorios también se quedan donde están, y las de la nube pueden seguir costando dinero.

Si la aplicación dio a tu usuario el permiso para usar Hyper-V, **Borrar todo** también se lo quita, y Windows te lo pregunta. `platform --erase` hace lo mismo que **Borrar todo** sin abrir la aplicación.

## Descarga directa o Microsoft Store

La descarga directa es la principal. La aplicación estará también en la Microsoft Store, para quien prefiera instalarla desde allí. Es el mismo programa, con estas diferencias:

| | Descarga directa | Microsoft Store |
| --- | --- | --- |
| Actualizaciones | Instalando la versión nueva | Automáticas |
| Preparar Hyper-V | Lo hace la aplicación, si quieres | A mano, con [estos pasos](prepare.es.md#hyper-v) |
| Cortar internet en todo el equipo durante un simulacro | Sí | No, solo en las máquinas |
| Carpeta de los datos | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Cada una tiene sus propios datos. Para pasar de una a otra, guarda una copia y recupérala en la otra.

<br>

<p align="center">
<b>Siguiente</b><br><br>
<a href="start.es.md"><img src="images/guide/card-start.es.svg" alt="Tu primer laboratorio. De cero a un ejercicio corregido" width="468"></a>
</p>
