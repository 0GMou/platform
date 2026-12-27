# Laboratorios

[English](labs.md) · [Volver al README](../README.es.md)

Cada ejercicio usa el entorno que necesita, y cada laboratorio se queda en el suyo:

| Entorno | Sistema | Requisitos |
| --- | --- | --- |
| Hyper-V | Windows, salvo la edición Home | Los de abajo |
| KVM | Linux de 64 bits (x86-64) | QEMU 7.2 o posterior, su firmware UEFI y OpenSSH |
| Contenedores | Windows y Linux | Podman o Docker |
| Proxmox | Cualquiera | Un servidor con Proxmox VE 9 o posterior. Desde la 9.1 para los ejercicios con solo una consola o con Windows |
| Cisco Modeling Labs | Cualquiera | El tuyo, versión 2.11 o posterior, o el que instala la aplicación en Hyper-V o KVM. Basta con la edición gratuita. Solo para equipos de red |
| Oracle Cloud | Cualquiera | Una cuenta. Solo se usa lo que tiene gratis, con máquinas Arm |
| AWS | Cualquiera | Una cuenta. Amazon te cobra lo que usen los laboratorios |

Hasta dónde se ha probado cada uno está [más abajo](#qué-se-ha-probado).

## Preparar el equipo

### Hyper-V

La aplicación lo prepara si quieres, con un botón que aparece cuando un laboratorio lo necesita. A mano se hace una sola vez, en PowerShell **como administrador**:

1. Activa Hyper-V: `Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All`
2. Permite que tu usuario lo use: `Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME`. Es un permiso amplio: los programas que abras podrán manejar máquinas virtuales y discos casi como un administrador
3. Reinicia el equipo.

### KVM

Se prepara una sola vez, y la virtualización debe estar activada en la BIOS:

1. Instala QEMU. En Debian y Ubuntu: `sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client`
2. Permite que tu usuario lo use: `sudo usermod -aG kvm $USER`
3. Carga ahora y en cada arranque el canal con las máquinas: `echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock`
4. Cierra la sesión y vuelve a entrar.

## Cómo funcionan

La aplicación no necesita ser administradora. Al empezar un ejercicio descarga la imagen del sistema (solo una vez), crea las máquinas y las redes del laboratorio y te da la orden para entrar desde tu propio terminal. Al corregir mira cómo han quedado las máquinas, sin usar su red. Al borrar un laboratorio se borran sus máquinas, sus discos y sus redes, y nada más. Si la aplicación se cierra, sus máquinas se guardan y dejan de consumir memoria; se puede cambiar en **Ajustes**.

Puede haber varios laboratorios encendidos a la vez:

- **Memoria:** cada máquina recibe hasta lo ideal que declara su certificación y nunca menos que el mínimo. Si otro laboratorio la necesita, ceden la que no usan. Si aun así no cabe, no se enciende: la aplicación dice cuánta falta y te deja elegir cuál guardar. En **Ajustes** eliges cuánta queda siempre libre para el equipo.
- **Red:** cada laboratorio tiene sus propias redes, separadas de las demás. Si la certificación pide internet, sus máquinas salen sin ver otros laboratorios, este equipo ni tu red, salvo para pedirle a este equipo su dirección y los nombres de internet. En Hyper-V lo hacen por la red `Default Switch`, y en KVM por la propia aplicación. No se crea ni cambia ninguna red NAT ni el cortafuegos.

Algunos escenarios sortean sus prácticas: cada una encadena varios ejercicios al azar, y el siguiente continúa en las mismas máquinas. Si te saltas uno que otro necesita, la aplicación lo deja resuelto. **Otra práctica** crea un laboratorio nuevo con otros ejercicios y datos, y **Repetir la práctica** vuelve a crear la misma.

Algunos ejercicios también comprueban qué programas usas. Solo entonces, y avisándote antes, las máquinas apuntan los que ejecutas, con todo lo que escribes detrás de su nombre. Ese registro no sale del laboratorio y se borra con él.

Algunos ejercicios dejan una máquina que no arranca o a la que nadie puede entrar. En ellos solo tienes su **consola**: lo que mostraría su pantalla desde que se enciende, con el menú de arranque, en tu propio terminal y con la orden que te da la página. Hay consola en Hyper-V, KVM y Proxmox.

## Contenedores

Un **contenedor** arranca en un momento y ocupa muy poco, pero no es una máquina completa:

- No tiene servicios del sistema, discos propios ni registro de los programas que usas. Un ejercicio que los necesite pide una máquina.
- Al guardarlo o volver a un punto conserva sus archivos, pero no lo que estaba en marcha. Por eso no sirve para los simulacros.
- Solo puede tener internet en Linux con Podman, `ip` y `nsenter`, porque con Docker vería tu red.
- Con Docker, dos laboratorios no pueden usar las mismas direcciones a la vez.

## Servidores y nube

**Proxmox**, **Cisco Modeling Labs**, **Oracle Cloud** y **AWS** se conectan en **Servidores y nube**, que dice paso a paso qué hacer. En Linux la clave necesita un almacén de credenciales como GNOME Keyring o KWallet, y `secret-tool`.

- **Claves:** solo están en el almacén de credenciales del sistema. No están en las copias de seguridad ni en los registros, y ninguna certificación las recibe. Las de Proxmox y Oracle Cloud solo gestionan lo que has preparado para los laboratorios.
- **Elección:** primero se usa este equipo, después tu servidor, y la nube solo si nada más puede hacer el ejercicio. En la misma página puedes elegir otro orden.
- **Coste:** antes de crear máquinas de pago ves lo que cuestan en tu región, encendidas y apagadas, y no se crea nada hasta que lo aceptas. Si la certificación crea algo más en tu cuenta, lo ves entero antes, pero su precio no se puede saber: míralo en la página de Amazon. Si al rehacer un laboratorio cambia algo o sube el precio, se vuelve a preguntar. No hay tope de gasto, así que usa una cuenta solo para los laboratorios. Lo que sigue costando está siempre a la vista en la barra de arriba.
- **Gratis en Oracle Cloud:** 2 procesadores, 12 GB de memoria, 200 GB de disco y 5 copias de disco, entre todos los laboratorios y todo lo demás que haya en la cuenta. Antes de crear o encender algo pregunta a la nube cuánto está ocupado, y lo que no cabe no se crea. Un laboratorio apagado sigue contando hasta que lo borras. Los laboratorios que necesitan más, o una máquina en dos redes, dicen por qué no pueden hacerse ahí. No sabe lo que la cuenta gastó antes en el mes: las horas gratuitas son para 2 procesadores encendidos todo el tiempo.
- **Apagado:** las máquinas de la nube se apagan siempre al cerrar la aplicación. Si este equipo deja de responder, se apagan solas a la media hora, y las de Proxmox a las cuatro horas. Oracle Cloud sigue contando como encendida una máquina que se apagó sola, hasta que vuelves a abrir la aplicación y esta la detiene. En AWS se siguen cobrando los discos hasta que borras el laboratorio y, si la máquina se apagó sola, también su dirección IP hasta que vuelves a abrir la aplicación. Una máquina que se ha quedado colgada no puede apagarse sola: si este equipo se estropea con un laboratorio de AWS encendido, mira la consola de Amazon.
- **Borrado:** todo se apunta antes de crearlo y lleva la marca de su laboratorio, y solo se borra eso. Si no hay conexión, se intenta de nuevo hasta conseguirlo, también después de cerrar la aplicación a la fuerza. Lo que lleva la marca pero no es de ningún laboratorio de este equipo se muestra para que puedas borrarlo.

En la nube, una máquina guardada conserva sus archivos pero no lo que estaba en marcha, así que no hay simulacros en ella.

### Ejercicios en tu propia cuenta de AWS

Algunos ejercicios se hacen en tu propia cuenta de AWS: creas en ella lo que piden. La aplicación te da una clave que dura una hora y solo puede gestionar esos tipos de recursos, y apunta lo que aparece mientras el laboratorio está abierto. Eso es lo que borra al final. Si algo apareció mientras no miraba, o no es tuyo, lo dices antes de que se borre nada. Si en la región ya hay algo que funciona, o puede funcionar, con un rol y es de un tipo que la clave puede cambiar, el laboratorio no se abre: con ella se podrían usar los permisos de ese rol. Por lo mismo, no crees algo así por tu cuenta mientras está abierto.

## Equipos de red

**Los equipos de red** funcionan en tu Cisco Modeling Labs, porque la licencia de Cisco solo permite usar ahí sus imágenes. La aplicación no descarga ninguna ni se las da a nadie. Puede instalarlo en este equipo a partir de los dos archivos que descargas de Cisco: crea una máquina virtual con 8 GB de memoria, la enciende cuando un laboratorio la necesita y la apaga después.

- **Consolas:** se entra en cada equipo por su consola, con una orden para tu terminal. Mientras la aplicación corrige un ejercicio usa esa consola, y después te la devuelve.
- **Puntos:** el simulador no guarda la memoria de un equipo. Al guardar un laboratorio o volver a un punto, cada equipo arranca con la configuración que tenía.
- **Límite:** la edición gratuita enciende 5 equipos a la vez, y los tuyos cuentan.

## Windows

Los ejercicios con Windows piden la ISO que diga la certificación, que se elige en «Imágenes», y funcionan en Hyper-V, KVM y Proxmox VE. La primera vez, la aplicación la instala sola en unos minutos.

- **Entrar:** por el escritorio o por un terminal. En KVM, el escritorio necesita el visor de TigerVNC (`vncviewer`). En Proxmox VE se abre en la web del servidor, en la que tienes que haber entrado antes.
- **Evaluación:** el laboratorio dice hasta cuándo funciona. La de Windows 11 tiene que activarse por internet desde el primer día o se apaga cada hora. La aplicación no activa nada.

## Qué se ha probado

**Hyper-V y KVM:** con máquinas reales. Las de KVM, en los equipos de GitHub.

**Contenedores:** con contenedores reales en Linux, con Podman y con Docker.

**Probado con Cisco Modeling Labs Free 2.11**, instalado por la aplicación en Hyper-V, con routers `iol-xe`, conmutadores `ioll2-xe` y ordenadores `alpine`. En KVM, en un servidor tuyo o con otros equipos, solo se ha probado con algo que se comporta como él.

**Todavía sin probar en un servidor físico:** Proxmox VE solo se ha probado en un servidor creado para las pruebas, dentro de un contenedor. Si algo no funciona en el tuyo, abre una incidencia.

**AWS y Oracle Cloud, probados en cuentas reales:** una de AWS en Irlanda y una de Oracle Cloud en Madrid, desde Windows. Crear, entrar, corregir, volver a un punto, apagar, encender y borrar, también cerrando la aplicación a la fuerza a mitad, sin dejar nada en la cuenta. Varias máquinas a la vez en Oracle Cloud, otras regiones, conectarse desde Linux y los laboratorios con máquinas y recursos de la cuenta a la vez solo se han probado con algo que se comporta como ellas.

**Después de esas pruebas cambiaron los permisos que necesita la clave de AWS.** Los nuevos todavía no se han probado en una cuenta real.
