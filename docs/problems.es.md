<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-problems-small.es.svg">
  <img src="images/guide/cover-problems.es.svg" alt="Guía: Resolver problemas. Busca en esta página una parte del mensaje que ves." width="100%">
</picture></p>

[English](problems.md) · [Guía](README.es.md)

<p align="center">
<a href="#al-abrir-la-aplicación"><img src="images/guide/card-opening.es.svg" alt="Al abrir la aplicación" width="308"></a>
<a href="#al-empezar-un-laboratorio"><img src="images/guide/card-starting.es.svg" alt="Al empezar un laboratorio" width="308"></a>
<a href="#al-hacer-un-ejercicio"><img src="images/guide/card-doing.es.svg" alt="Al hacer un ejercicio" width="308"></a>
<a href="#con-tu-propia-imagen"><img src="images/guide/card-image.es.svg" alt="Con tu propia imagen" width="308"></a>
<a href="#con-un-servidor-o-la-nube"><img src="images/guide/card-server.es.svg" alt="Con un servidor o la nube" width="308"></a>
<a href="#con-tus-datos"><img src="images/guide/card-data.es.svg" alt="Con tus datos" width="308"></a>
</p>

Si algo ha fallado, **Actividad** guarda cada operación con su detalle técnico.

## Al abrir la aplicación

### Windows no abre el programa

Todavía no está firmado, así que Windows no lo conoce. En el aviso, elige **Más información** y **Ejecutar de todas formas**. Si el equipo tiene activado el Control inteligente de aplicaciones de Windows 11, puede bloquearlo sin darte esa opción.

Si antes se abría y ya no, abre otra vez su instalador: vuelve a poner sus archivos. También puedes desinstalarlo, desde **Configuración**, **Aplicaciones**. En los dos casos se quedan tu progreso y tus laboratorios.

### «Abre la aplicación desde tu equipo»

Has abierto la página desde un marcador o una pestaña antigua. Inicia la aplicación y se abrirá sola.

## Al empezar un laboratorio

| Mensaje | Qué hacer |
| --- | --- |
| **Hyper-V no está disponible en este equipo** | Elige **Preparar Hyper-V** o sigue [los pasos a mano](prepare.es.md#hyper-v). La edición Home no lo tiene |
| **Tu usuario no puede usar Hyper-V** | Cierra la sesión de Windows y vuelve a entrar. Si sigue igual, haz [el segundo paso](prepare.es.md#hyper-v) |
| **Ya estaba preparado**, y no funciona | Reinicia el equipo. Si sigue igual, activa la virtualización del procesador en la BIOS |
| **Faltan KVM o QEMU** | Sigue [los pasos de KVM](prepare.es.md#kvm) y comprueba la virtualización en la BIOS |
| **Tu usuario no puede usar KVM** | Haz los pasos 2 y 3 [de KVM](prepare.es.md#kvm), cierra la sesión y vuelve a entrar |
| **Se necesita Podman o Docker para hacer contenedores** | Instala uno de los dos, o ábrelo si ya lo tienes. Con Docker en Linux, tu usuario tiene que estar en el grupo `docker`: mira [Contenedores](prepare.es.md#contenedores) |
| **El laboratorio se hizo con Docker, que ahora no responde** (o con Podman) | Cada laboratorio se queda en el programa que lo hizo: abre ese para usarlo. Si Docker ya está abierto en Linux, falta tu usuario en el grupo `docker`: mira [Contenedores](prepare.es.md#contenedores). Si ya no está instalado, el laboratorio solo se puede borrar |
| **No hay memoria libre suficiente** | Guarda otro laboratorio, cierra programas o baja **Memoria siempre libre** en **Ajustes** |
| **No hay espacio libre suficiente** | Borra laboratorios que no uses y, en **Imágenes**, las que estén sin usar |
| **Hyper-V no puede dárselo: falta su red «Default Switch»** | Es la red con la que Hyper-V da internet. Reinicia el equipo para que Windows la vuelva a crear |
| **Otra red de este equipo ya usa las mismas direcciones** | Con contenedores, borra el otro laboratorio que las usa |

## Al hacer un ejercicio

| Qué ocurre | Qué hacer |
| --- | --- |
| **No puedo copiar la orden** | Si el navegador no deja, la página la muestra ya seleccionada: pulsa `Ctrl+C` |
| **Falta el cliente OpenSSH** | Instálalo. En Windows está en **Configuración**, **Características opcionales** |
| **Una máquina no responde** | En el laboratorio, elige **Reiniciar**. Si no basta, vuelve a un punto o **Empezar de nuevo** |
| **Un laboratorio guardado no vuelve a encenderse** | Tras algunas actualizaciones del ordenador ya no se puede recuperar lo que sus máquinas tenían en memoria. Elige **Apagar** y después **Encender**: los discos se conservan, y solo se pierde lo que no se había escrito en ellos |
| **Falta una máquina** | Alguien la ha borrado por fuera. Borra el laboratorio y empieza de nuevo |
| **La consola no muestra nada** | Pulsa Intro. Si la aplicación está corrigiendo, espera a que te la devuelva |
| **Un objetivo no se consigue y creo que está bien** | **Ver el motivo** enseña qué se esperaba y qué hay. Si el error es del ejercicio, usa **Avisar de un error**, en **Información** de la certificación |

## Con tu propia imagen

| Mensaje | Qué hacer |
| --- | --- |
| **Es una ISO de instalación** | Esa certificación no sabe instalarla. Elige el disco para máquinas virtuales (`.qcow2`, `.vhdx`, `.vhd` o `.raw`), que suele estar en la misma página |
| **El archivo está comprimido** | Descomprímelo y elige el disco que contiene |
| **La certificación no admite este archivo** | Descarga exactamente la versión que pide |
| **Tu disco ha cambiado o ya no está** | Elígelo otra vez en **Imágenes** |

## Con un servidor o la nube

| Mensaje | Qué hacer |
| --- | --- |
| **El almacén de credenciales del sistema no responde** | En Linux, instala GNOME Keyring o KWallet, y `secret-tool` |
| **A la clave le falta un permiso** | En Proxmox, pega de nuevo el script. En la nube, copia de nuevo los permisos. Los dos están en **Servidores y nube** |
| **El servidor ha dejado una máquina bloqueada** | Pasa si el servidor se apaga mientras hace algo con ella. Copia la orden del detalle técnico y ejecútala en la consola del servidor |
| **El certificado del servidor no es el que aceptaste** | Compara la huella otra vez. Si no la reconoces, no sigas |
| **La nube no acepta la clave** | Si acabas de crearla, espera unos minutos y prueba con la misma |
| **El reloj de este equipo no está en hora** | Pon bien la fecha, la hora y la zona horaria del sistema. A la clave no le pasa nada |
| **Oracle no tiene ahora máquinas Arm libres** | Prueba más tarde. No depende de tu cuenta |
| **No cabe en lo que tu cuenta tiene gratis** | Borra otro laboratorio: apagado sigue contando |
| **El registro de lo que este laboratorio tiene en tu cuenta está dañado** | Borra el laboratorio: se borran sus máquinas y se cierra su clave. Después borra en la consola de la nube lo que creaste para él y elige **Olvidarlo sin borrarlo** |
| **Hay otros laboratorios** | Son de otro equipo tuyo, o restos que pueden costar dinero. Elige **Borrar** solo si son restos |

## Con tus datos

**He roto algo o quiero volver atrás.** La aplicación guarda copias automáticas. Están en **Ajustes**, **Copia de seguridad**.

**«Los datos son de una versión más reciente».** Has instalado una versión anterior a la que usabas. Instala la [última](https://github.com/0GMou/platform/releases/latest).

## Si no está aquí

[Abre una incidencia](https://github.com/0GMou/platform/issues), en español o en inglés, con el mensaje, su detalle técnico y la versión, que está en **Ajustes**. Revisa antes que no lleve nada privado. Si es un fallo de seguridad, comunícalo [en privado](../SECURITY.md).
