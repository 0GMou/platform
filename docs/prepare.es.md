<p><picture>
  <source media="(max-width: 600px)" srcset="images/guide/cover-prepare-small.es.svg">
  <img src="images/guide/cover-prepare.es.svg" alt="Guía: Preparar tu equipo. Los laboratorios se hacen con lo que tu sistema ya sabe usar." width="100%">
</picture></p>

[English](prepare.md) · [Guía](README.es.md)

<p align="center">
<a href="#hyper-v"><img src="images/guide/card-hyperv.es.svg" alt="Hyper-V. Windows Pro, Enterprise o Education" width="308"></a>
<a href="#contenedores"><img src="images/guide/card-containers.es.svg" alt="Contenedores. Windows o Linux, con Podman o Docker" width="308"></a>
<a href="#kvm"><img src="images/guide/card-kvm.es.svg" alt="KVM. Linux de 64 bits (x86-64)" width="308"></a>
</p>

Windows Home no tiene Hyper-V: usa contenedores, [un servidor o la nube](remote.es.md).

La virtualización del procesador tiene que estar activada en la BIOS. Los equipos de red de Cisco van aparte, en [Servidores y nube](remote.es.md#cisco-modeling-labs).

## Hyper-V

**Con un botón.** Cuando un laboratorio lo necesita, la aplicación ofrece **Preparar Hyper-V**. Acepta el permiso de Windows y haz lo que te pida al terminar: cerrar la sesión o reiniciar.

**A mano.** En PowerShell, **como administrador**:

1. Activa Hyper-V.

   ```powershell
   Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All
   ```

2. Permite que tu usuario lo use.

   ```powershell
   Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME
   ```

3. Reinicia el equipo.

> **Cuidado.** El segundo paso es un permiso amplio: los programas que abras podrán manejar máquinas virtuales y discos casi como un administrador. Si el equipo no es tuyo, consúltalo antes.

## KVM

Necesitas QEMU 7.2 o posterior, su firmware UEFI y OpenSSH. Se hace una sola vez. Las órdenes son para Debian y Ubuntu:

1. Instala QEMU.

   ```sh
   sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client
   ```

2. Permite que tu usuario lo use.

   ```sh
   sudo usermod -aG kvm $USER
   ```

3. Carga, ahora y en cada arranque, el canal con las máquinas.

   ```sh
   echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock
   ```

4. Cierra la sesión y vuelve a entrar.

## Contenedores

Instala Podman o Docker. Un contenedor arranca en un momento y ocupa muy poco, pero no es una máquina completa:

- **Docker en Linux:** solo responde a los usuarios del grupo `docker`. Para añadir el tuyo, ejecuta `sudo usermod -aG docker $USER`, cierra la sesión y vuelve a entrar ([pasos de Docker](https://docs.docker.com/engine/install/linux-postinstall/)). **Estar en ese grupo equivale a tener permisos de administrador.** Podman no lo necesita.
- **No sirve para todo.** No tiene servicios del sistema, discos propios ni registro de los programas que usas. El ejercicio que los necesita pide una máquina, y los simulacros también.
- **Al guardarlo** conserva sus archivos, pero no lo que estaba en marcha.
- **Internet:** solo en Linux con Podman, `ip` y `nsenter`, porque con Docker vería tu red.
- **Direcciones:** con Docker, dos laboratorios no pueden usar las mismas a la vez.
- **Si tienes los dos:** los laboratorios nuevos se hacen con Podman, y los que ya tienes se quedan en el programa que los hizo.
- **En Windows:** los dos trabajan dentro de una máquina virtual, y los laboratorios solo tienen la memoria y los procesadores de ella. Si los has limitado, está en `.wslconfig` o en los ajustes del programa.

## Ejercicios con Windows

1. Descarga la ISO que diga la certificación.
2. En **Imágenes**, elígela con **Elegir tu propio disco**.
3. Empieza el ejercicio. La primera vez, la aplicación instala Windows sola, en unos minutos.

Funcionan en Hyper-V, KVM y Proxmox VE. Se entra por el escritorio o por un terminal. En KVM, el escritorio necesita el visor de TigerVNC (`vncviewer`).

El laboratorio dice hasta cuándo funciona la evaluación. La de Windows 11 tiene que activarse por internet desde el primer día, o se apaga cada hora. La aplicación no activa nada.

## Qué se ha probado

| Entorno | Con qué |
| --- | --- |
| Hyper-V | Máquinas reales |
| KVM | Máquinas reales, en los equipos de GitHub |
| Contenedores | Reales, en Linux, con Podman y con Docker |

Lo demás está en [Servidores y nube](remote.es.md#qué-se-ha-probado).

<br>

<p align="center">
<b>Siguiente</b><br><br>
<a href="labs.es.md"><img src="images/guide/card-labs.es.svg" alt="Usar los laboratorios. Guardar, volver atrás, la memoria y las redes" width="468"></a>
</p>
