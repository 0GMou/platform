# Instalar, actualizar y desinstalar

[English](install.md) · [Volver al README](../README.es.md)

Descarga la [última versión](https://github.com/0GMou/platform/releases/latest). En Windows, abre `platform-windows-x86-64.msi`. En Linux, descomprime `platform-linux-x86-64.tar.gz` y ejecuta su `install.sh`. Para actualizarla, haz lo mismo con la versión nueva. También puedes [compilar la aplicación](development.es.md#compilar).

**Si Windows no abre el programa.** Todavía no está firmado, así que Windows puede avisar de que no lo conoce y dejarte elegir «Ejecutar de todas formas». Si el equipo tiene activado el Control inteligente de aplicaciones de Windows 11, puede bloquearlo sin darte esa opción, aunque lo hayas compilado tú.

## Dónde están tus datos

| Sistema | Carpeta de los datos |
| --- | --- |
| Windows | `%LOCALAPPDATA%\learning-platform` |
| Linux | `~/.local/share/learning-platform` |

## Desinstalar

Antes de quitarla, elige **Ajustes**, **Borrar todo**: borra los laboratorios de este equipo, de tu servidor y de la nube, y después todo lo demás. Si fue la aplicación la que dio a tu usuario el permiso para usar Hyper-V, también se lo quita, y Windows te lo pregunta. Si solo quitas el programa, tu progreso se queda en la carpeta de los datos, y las máquinas de tus laboratorios donde están. `platform --erase` hace lo mismo sin abrirla.

## Descarga directa o Microsoft Store

La descarga directa es la principal. La aplicación estará también en la Microsoft Store, para quien prefiera instalarla desde allí. Es el mismo programa, con el mismo código:

| | Descarga directa | Microsoft Store |
| --- | --- | --- |
| Actualizaciones | Instalando la versión nueva | Automáticas |
| Preparar Hyper-V | La aplicación, si quieres | A mano, con [estos pasos](labs.es.md#hyper-v) |
| Cortar internet en todo el equipo durante un simulacro | Sí | No, solo el de las máquinas: la Store no admite programas que pidan permiso de administrador |
| Carpeta de los datos | `%LOCALAPPDATA%\learning-platform` | `%USERPROFILE%\.learning-platform` |

Cada una tiene sus propios datos. Para pasar de una a otra, guarda una copia en **Ajustes** y recupérala en la otra.
